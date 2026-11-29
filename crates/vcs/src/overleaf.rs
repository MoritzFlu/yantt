//! Overleaf projects as shared git repositories (`overleaf/<name>`, kind
//! `overleaf`). Needs Overleaf's git integration, a premium feature of the
//! project owner. Never prompts: the token comes from the caller and goes to a
//! credential helper through stdin (see [`crate::cred`]).

use crate::cred::{self, Helper};
use crate::ops::{PullOutcome, Repo};
use crate::repo::RepoMap;
use crate::run::{Git, Kind};
use crate::{VcsError, exclude};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// The only clone URL form: `https://git.overleaf.com/<project id>`.
pub const URL_PREFIX: &str = "https://git.overleaf.com/";
/// Shown when Overleaf refuses access because the plan lacks the feature.
pub const PREMIUM_HINT: &str = "Overleaf refused access: git integration is a premium feature that the project owner's plan must include (Overleaf menu > Git shows whether it is available), and the token must belong to a user with access to the project";

/// Options of [`add`]; the default is the production behaviour.
#[derive(Clone)]
pub struct Opts {
    /// Makes the git runner for a directory.
    pub git: Arc<dyn Fn(&Path) -> Git + Send + Sync>,
    /// The credential helper (`None`: detect libsecret, else the store file).
    pub helper: Option<Helper>,
    /// Further accepted URL prefixes. Tests only (a `file://` bare repo).
    pub extra_url_prefixes: Vec<String>,
}

impl Default for Opts {
    fn default() -> Self {
        Self {
            git: Arc::new(|p: &Path| Git::new(p)),
            helper: None,
            extra_url_prefixes: Vec::new(),
        }
    }
}

/// What [`add`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Added {
    /// Repo path relative to the vault (`overleaf/<name>`).
    pub path: String,
    /// Warning to show to the user (plaintext token store).
    pub warning: Option<String>,
}

impl Added {
    /// The report of `overleaf add` for the user: what was added, and the warning
    /// (if any) on a line of its own.
    pub fn message(&self) -> String {
        let mut m = format!("added {}", self.path);
        if let Some(w) = &self.warning {
            m.push_str("\nwarning: ");
            m.push_str(w);
        }
        m
    }
}

/// The report of a finished export: the commit that was pushed, if there was one.
pub fn pushed_message(sha: Option<&str>) -> String {
    match sha {
        Some(s) => format!("pushed {}", &s[..s.len().min(10)]),
        None => "pushed".to_owned(),
    }
}

fn cfg(m: impl Into<String>) -> VcsError {
    VcsError::Config(m.into())
}

/// Checks the clone URL and returns the project id.
///
/// # Errors
/// Anything but `https://git.overleaf.com/<alphanumeric id>`.
pub fn validate_url(url: &str, extra: &[String]) -> Result<String, VcsError> {
    if extra.iter().any(|p| url.starts_with(p.as_str())) {
        let id = url.rsplit('/').next().unwrap_or("");
        return Ok(slugify(id).unwrap_or_else(|| "project".into()));
    }
    let id = url
        .strip_prefix(URL_PREFIX)
        .filter(|id| {
            !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric())
        })
        .ok_or_else(|| {
            cfg(format!(
                "not an Overleaf git URL (expected {URL_PREFIX}<project id>)"
            ))
        })?;
    Ok(id.to_owned())
}

/// A directory name from a project name: lowercase ASCII letters and digits
/// separated by single dashes. `None` if nothing is left.
pub fn slugify(name: &str) -> Option<String> {
    let mut out = String::new();
    let mut dash = false;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            if dash && !out.is_empty() {
                out.push('-');
            }
            dash = false;
            out.push(c.to_ascii_lowercase());
        } else {
            dash = true;
        }
    }
    (!out.is_empty()).then(|| out.chars().take(64).collect())
}

/// Whether a failure means "no access because of the plan or permissions".
pub fn is_premium_error(e: &VcsError) -> bool {
    match e {
        VcsError::Git(g) => {
            let s = g.stderr_tail.to_lowercase();
            s.contains("403") || s.contains("premium") || s.contains("forbidden")
        }
        _ => false,
    }
}

/// Turns an access failure into [`VcsError::PremiumRequired`].
fn map_access(e: VcsError) -> VcsError {
    if is_premium_error(&e) {
        VcsError::PremiumRequired(PREMIUM_HINT.to_owned())
    } else {
        e
    }
}

fn is_auth_error(e: &VcsError) -> bool {
    matches!(e, VcsError::Git(g) if {
        let s = g.stderr_tail.to_lowercase();
        s.contains("authentication failed") || s.contains("401")
    })
}

fn append_entry(root: &Path, rel: &str) -> Result<(), VcsError> {
    let file = root.join(".notes.toml");
    let old = match std::fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.into()),
    };
    let mut new = old.clone();
    if !new.is_empty() && !new.ends_with('\n') {
        new.push('\n');
    }
    if !new.is_empty() {
        new.push('\n');
    }
    // `rel` is a slug below `overleaf/`: no characters that need escaping.
    new.push_str(&format!(
        "[[repo]]\npath = \"{rel}\"\nmode = \"shared\"\nkind = \"overleaf\"\n"
    ));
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

/// Clones the Overleaf project `url` into `<vault>/overleaf/<slug(name)>` as a
/// shared repository and registers it in `.notes.toml`.
///
/// # Errors
/// Bad URL or name, an existing path, [`VcsError::PremiumRequired`], or git or
/// file system failure. A failed clone leaves nothing behind.
pub fn add(
    vault: &Path,
    url: &str,
    name: &str,
    token: &str,
    opts: &Opts,
) -> Result<Added, VcsError> {
    let id = validate_url(url, &opts.extra_url_prefixes)?;
    let slug = if name.trim().is_empty() {
        slugify(&id)
    } else {
        slugify(name)
    }
    .ok_or_else(|| cfg("the name has no letters or digits"))?;
    let rel = format!("overleaf/{slug}");
    let dest = vault.join(&rel);
    if dest.exists() || dest.symlink_metadata().is_ok() {
        return Err(cfg(format!("{rel} already exists")));
    }
    if RepoMap::load(vault, false)?
        .repos()
        .iter()
        .any(|r| r.path == Path::new(&rel))
    {
        return Err(cfg(format!("{rel} is already a repository of this vault")));
    }
    let runner = (opts.git)(vault);
    let helper = match &opts.helper {
        Some(h) => h.clone(),
        None => {
            let store = cred::default_store_path()
                .ok_or_else(|| cfg("cannot find a state directory for the token"))?;
            cred::detect(&runner, store)
        }
    };
    let warning = helper
        .is_plaintext()
        .then(|| cred::PLAINTEXT_WARNING.to_owned());

    cred::approve(&runner, &helper, token)?;
    let made_overleaf_dir = !vault.join("overleaf").exists();
    std::fs::create_dir_all(vault.join("overleaf"))?;
    let hargs = cred::helper_args(&helper);
    let mut args: Vec<&str> = hargs.iter().map(String::as_str).collect();
    let dest_s = dest.display().to_string();
    args.extend(["clone", "-q", "--", url, &dest_s]);
    let cloned = runner.run(&args, Kind::Network, None);
    let cleanup = || {
        let _ = std::fs::remove_dir_all(&dest);
        if made_overleaf_dir {
            let _ = std::fs::remove_dir(vault.join("overleaf"));
        }
    };
    if let Err(e) = cloned {
        cleanup();
        if is_auth_error(&e) {
            let _ = cred::reject(&runner, &helper);
        }
        return Err(map_access(e));
    }
    let finish = || -> Result<(), VcsError> {
        cred::configure(&(opts.git)(&dest), &helper)?;
        append_entry(vault, &rel)?;
        let map = RepoMap::load(vault, vault.join(".git").is_dir())?;
        if vault.join(".git").is_dir() {
            exclude::update(vault, &map.nested_paths(), false)?;
        }
        Ok(())
    };
    if let Err(e) = finish() {
        cleanup();
        return Err(e);
    }
    Ok(Added { path: rel, warning })
}

fn checked_rel(p: &Path) -> Result<(), VcsError> {
    if p.as_os_str().is_empty()
        || !p
            .components()
            .all(|c| matches!(c, Component::Normal(n) if n != ".git"))
    {
        return Err(cfg(format!("bad path in the export: {}", p.display())));
    }
    Ok(())
}

/// Brings the Overleaf repository up to date, copies `files` (source path,
/// path inside the repository) into it, commits with the user's `message` and
/// pushes. A diverged upstream is merged and the merge is committed together
/// with the files; conflicts stop the export with the work tree in merge state.
///
/// # Errors
/// Missing identity, a merge in progress, conflicts ([`VcsError::Unresolved`]),
/// local changes in the way, [`VcsError::PremiumRequired`], or git failure.
pub fn push_export(
    repo: &Repo,
    files: &[(PathBuf, PathBuf)],
    message: &str,
) -> Result<Option<String>, VcsError> {
    if message.trim().is_empty() {
        return Err(cfg("the commit message is empty"));
    }
    for (_, dst) in files {
        checked_rel(dst)?;
    }
    repo.check_identity()?;
    match repo.pull().map_err(map_access)? {
        PullOutcome::Conflicts { files, .. } => return Err(VcsError::Unresolved(files)),
        PullOutcome::UpToDate | PullOutcome::FastForwarded | PullOutcome::Merging { .. } => {}
    }
    let root = repo.git().path();
    for (src, dst) in files {
        let to = root.join(dst);
        if let Some(dir) = to.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::copy(src, &to)?;
    }
    let sha = repo.commit_all(message, true)?;
    repo.push().map_err(map_access)?;
    Ok(sha)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_assembled_here() {
        let a = Added {
            path: "overleaf/p".into(),
            warning: None,
        };
        assert_eq!(a.message(), "added overleaf/p");
        let a = Added {
            warning: Some("plaintext".into()),
            ..a
        };
        assert_eq!(a.message(), "added overleaf/p\nwarning: plaintext");
        assert_eq!(
            pushed_message(Some("0123456789abcdef")),
            "pushed 0123456789"
        );
        assert_eq!(pushed_message(None), "pushed");
    }

    #[test]
    fn urls() {
        assert_eq!(
            validate_url("https://git.overleaf.com/5f3c9a1b2d", &[]).unwrap(),
            "5f3c9a1b2d"
        );
        for bad in [
            "http://git.overleaf.com/abc",
            "https://git.overleaf.com/",
            "https://git.overleaf.com/abc/def",
            "https://git.overleaf.com/abc?x=1",
            "https://user@git.overleaf.com/abc",
            "https://git.overleaf.com.evil.org/abc",
            "https://evil.org/git.overleaf.com/abc",
            "file:///tmp/x",
            "ssh://git.overleaf.com/abc",
        ] {
            assert!(validate_url(bad, &[]).is_err(), "{bad}");
        }
    }

    #[test]
    fn slugs() {
        assert_eq!(slugify("My Thesis (v2)!").unwrap(), "my-thesis-v2");
        assert_eq!(slugify("..//x").unwrap(), "x");
        assert!(slugify("../..").is_none());
        assert!(slugify("   ").is_none());
    }

    #[test]
    fn premium_detection() {
        let g = |s: &str| {
            VcsError::Git(crate::GitError {
                code: Some(128),
                stderr_tail: s.into(),
                timed_out: false,
                subcommand: "clone".into(),
            })
        };
        assert!(is_premium_error(&g(
            "fatal: unable to access: The requested URL returned error: 403"
        )));
        assert!(!is_premium_error(&g("fatal: could not resolve host")));
        assert!(matches!(
            map_access(g("error: 403")),
            VcsError::PremiumRequired(_)
        ));
    }

    // ---- integration with a file:// bare repository standing in for Overleaf

    use crate::test_util::Sandbox;

    const TOKEN: &str = "olp_SECRET_token_0123456789";

    struct Fx {
        sb: Arc<Sandbox>,
        vault: PathBuf,
        remote: String,
        seed: Repo,
        store: PathBuf,
        opts: Opts,
    }

    fn fx() -> Fx {
        let sb = Arc::new(Sandbox::new());
        let remote = sb.bare("remote.git");
        let seed = sb.clone_of(&remote, "seed");
        std::fs::write(seed.git().path().join("main.tex"), "one\n").unwrap();
        seed.commit_all("init", false).unwrap();
        seed.git()
            .run(&["push", "-u", "origin", "HEAD"], Kind::Network, None)
            .unwrap();
        let vault = sb.dir.path().join("vault");
        sb.init_at(&vault);
        let store = sb.dir.path().join("state/yantt/git-credentials");
        let s2 = Arc::clone(&sb);
        let opts = Opts {
            git: Arc::new(move |p: &Path| s2.git(p)),
            helper: Some(Helper::Store(store.clone())),
            extra_url_prefixes: vec!["file://".into()],
        };
        Fx {
            sb,
            vault,
            remote,
            seed,
            store,
            opts,
        }
    }

    fn with_identity(r: &Repo) {
        for (k, v) in [("user.name", "T"), ("user.email", "t@example.com")] {
            r.git().run(&["config", k, v], Kind::Local, None).unwrap();
        }
    }

    fn all_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                all_files(&p, out);
            } else {
                out.push(p);
            }
        }
    }

    #[test]
    fn add_clones_registers_and_hides_the_token() {
        use std::os::unix::fs::PermissionsExt;
        let f = fx();
        let added = add(&f.vault, &f.remote, "My Thesis", TOKEN, &f.opts).unwrap();
        assert_eq!(added.path, "overleaf/my-thesis");
        assert!(added.warning.is_some());
        let clone = f.vault.join("overleaf/my-thesis");
        assert!(clone.join("main.tex").is_file());

        let map = RepoMap::load(&f.vault, false).unwrap();
        let spec = &map.repos()[0];
        assert_eq!(spec.path, Path::new("overleaf/my-thesis"));
        assert_eq!(spec.mode, crate::Mode::Shared);
        assert_eq!(spec.kind, crate::Kind::Overleaf);
        let ex = std::fs::read_to_string(f.vault.join(".git/info/exclude")).unwrap();
        assert!(ex.contains("/overleaf/my-thesis/"));

        // Repo-local scoped helper, no secret anywhere in the vault.
        let cfg = std::fs::read_to_string(clone.join(".git/config")).unwrap();
        assert!(cfg.contains("https://git.overleaf.com"), "{cfg}");
        let mut files = Vec::new();
        all_files(&f.vault, &mut files);
        for p in files {
            let b = std::fs::read(&p).unwrap();
            assert!(
                !b.windows(TOKEN.len()).any(|w| w == TOKEN.as_bytes()),
                "token in {}",
                p.display()
            );
        }
        // Plaintext fallback: the token is only in the 0600 store file.
        let st = std::fs::read_to_string(&f.store).unwrap();
        assert!(st.contains(TOKEN));
        assert_eq!(
            std::fs::metadata(&f.store).unwrap().permissions().mode() & 0o777,
            0o600
        );

        // Registering twice is refused and leaves everything as it was.
        let before = std::fs::read_to_string(f.vault.join(".notes.toml")).unwrap();
        assert!(add(&f.vault, &f.remote, "my thesis", TOKEN, &f.opts).is_err());
        assert_eq!(
            std::fs::read_to_string(f.vault.join(".notes.toml")).unwrap(),
            before
        );
    }

    #[test]
    fn registering_keeps_the_todo_table_round_trip() {
        let f = fx();
        let todo = "[todo]\ndir = \"tasks\"\n\n[[todo.status]]\nname = \"open\"\ncategory = \"open\"\n\n[[todo.status]]\nname = \"done\"\ncategory = \"done\"\ncolor = \"green\"\n";
        std::fs::write(f.vault.join(".notes.toml"), todo).unwrap();
        add(&f.vault, &f.remote, "my thesis", TOKEN, &f.opts).unwrap();
        let text = std::fs::read_to_string(f.vault.join(".notes.toml")).unwrap();
        assert!(text.starts_with(todo), "{text}");
        let parsed = yantt_config::notes::parse(&text).unwrap();
        assert_eq!(parsed.repos.len(), 1);
        assert_eq!(parsed.todo.dir, "tasks");
        assert_eq!(parsed.todo.statuses.len(), 2);
        assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
        assert_eq!(RepoMap::load(&f.vault, false).unwrap().repos().len(), 1);
    }

    #[test]
    fn failed_clone_leaves_nothing() {
        let f = fx();
        let bad = format!("{}-missing", f.remote);
        assert!(add(&f.vault, &bad, "x", TOKEN, &f.opts).is_err());
        assert!(!f.vault.join("overleaf").exists());
        assert!(!f.vault.join(".notes.toml").exists());
    }

    #[test]
    fn real_url_is_enforced_without_override() {
        let f = fx();
        let mut o = f.opts.clone();
        o.extra_url_prefixes.clear();
        assert!(add(&f.vault, &f.remote, "x", TOKEN, &o).is_err());
        assert!(!f.vault.join("overleaf").exists());
    }

    fn pushed(f: &Fx, file: &str) -> Option<String> {
        let _ = f
            .seed
            .git()
            .exec(&["pull", "-q", "--ff-only"], Kind::Network, None);
        std::fs::read_to_string(f.seed.git().path().join(file)).ok()
    }

    #[test]
    fn push_export_round_trip_and_pull_first() {
        let f = fx();
        add(&f.vault, &f.remote, "p", TOKEN, &f.opts).unwrap();
        let r = Repo::new(f.sb.git(&f.vault.join("overleaf/p")));
        with_identity(&r);
        let src = f.sb.dir.path().join("out.pdf.txt");
        std::fs::write(&src, "exported\n").unwrap();

        // Someone else pushed meanwhile: the export pulls first.
        std::fs::write(f.seed.git().path().join("other.tex"), "theirs\n").unwrap();
        f.seed.commit_all("theirs", false).unwrap();
        f.seed.git().run(&["push"], Kind::Network, None).unwrap();
        let sha =
            push_export(&r, &[(src.clone(), "build/out.txt".into())], "export notes").unwrap();
        assert!(sha.is_some());
        assert_eq!(pushed(&f, "build/out.txt").as_deref(), Some("exported\n"));
        assert_eq!(pushed(&f, "other.tex").as_deref(), Some("theirs\n"));
        let log = r
            .git()
            .run_text(&["log", "-1", "--format=%s"], Kind::Local)
            .unwrap();
        assert_eq!(log, "export notes");

        // Diverged: a local commit and a remote commit; one merge commit carries the export.
        std::fs::write(r.git().path().join("local.tex"), "mine\n").unwrap();
        r.commit_all("local", false).unwrap();
        std::fs::write(f.seed.git().path().join("remote.tex"), "r\n").unwrap();
        f.seed.commit_all("remote", false).unwrap();
        f.seed.git().run(&["push"], Kind::Network, None).unwrap();
        std::fs::write(&src, "v2\n").unwrap();
        push_export(&r, &[(src, "build/out.txt".into())], "export 2").unwrap();
        assert_eq!(pushed(&f, "build/out.txt").as_deref(), Some("v2\n"));
        assert_eq!(pushed(&f, "local.tex").as_deref(), Some("mine\n"));
        assert_eq!(pushed(&f, "remote.tex").as_deref(), Some("r\n"));
    }

    #[test]
    fn push_export_refuses_bad_input() {
        let f = fx();
        add(&f.vault, &f.remote, "p", TOKEN, &f.opts).unwrap();
        let r = Repo::new(f.sb.git(&f.vault.join("overleaf/p")));
        assert!(push_export(&r, &[], " ").is_err());
        for dst in ["../x", "/abs", ".git/config", ""] {
            assert!(push_export(&r, &[("/etc/hostname".into(), dst.into())], "m").is_err());
        }
        // No identity: refused, nothing invented.
        assert!(matches!(
            push_export(&r, &[], "m"),
            Err(VcsError::IdentityMissing(_))
        ));
    }

    #[test]
    fn conflicts_stop_the_export() {
        let f = fx();
        add(&f.vault, &f.remote, "p", TOKEN, &f.opts).unwrap();
        let r = Repo::new(f.sb.git(&f.vault.join("overleaf/p")));
        with_identity(&r);
        std::fs::write(r.git().path().join("main.tex"), "mine\n").unwrap();
        r.commit_all("l", false).unwrap();
        std::fs::write(f.seed.git().path().join("main.tex"), "theirs\n").unwrap();
        f.seed.commit_all("r", false).unwrap();
        f.seed.git().run(&["push"], Kind::Network, None).unwrap();
        let e = push_export(&r, &[], "m").unwrap_err();
        assert_eq!(e, VcsError::Unresolved(vec!["main.tex".into()]));
        assert!(r.merge_in_progress().unwrap());
    }
}
