//! Credentials for https remotes (Overleaf's git bridge, or any https URL).
//!
//! Overleaf accepts the user name `git` and an authentication token as the
//! password. The token goes to a credential helper through `git credential
//! approve` on stdin: never into argv, config files, the environment or logs.
//! The helper is scoped to one [`Target`] (the Overleaf host, or one repository
//! URL) so that no other remote sees it; it is the libsecret helper if that
//! works, else a `store` file of mode 0600 in the state directory (plaintext:
//! callers show the warning).

use crate::VcsError;
use crate::run::{Git, Kind, Output};
use std::path::{Path, PathBuf};

/// The Overleaf git host.
pub const HOST: &str = "git.overleaf.com";
/// The user name Overleaf expects.
pub const USERNAME: &str = "git";
/// Warning for the plaintext fallback.
pub const PLAINTEXT_WARNING: &str = "no working keyring (git-credential-libsecret with a Secret Service) found: the token is stored as plain text in a file readable only by you";

/// What a token is valid for: the scope of the credential helper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// `https://host` or `https://host/path` (no user name): the config scope.
    scope: String,
    host: String,
    /// Repository path without leading slash; sent to the helper if not empty.
    path: String,
    username: String,
}

impl Target {
    /// Overleaf: the whole host, user name `git`.
    pub fn overleaf() -> Self {
        Self {
            scope: format!("https://{HOST}"),
            host: HOST.to_owned(),
            path: String::new(),
            username: USERNAME.to_owned(),
        }
    }

    /// One repository on an https host. The user name is the one in the URL
    /// (`https://user@host/...`), else `git`; the scope includes the path, so a
    /// token for one repository is never offered for another.
    ///
    /// # Errors
    /// Not an `https://host/path` URL, or a URL with a port, query or fragment
    /// or characters that would break the credential protocol.
    pub fn https(url: &str) -> Result<Self, VcsError> {
        let bad = || {
            VcsError::Config("a token needs an https:// URL of the form https://host/path".into())
        };
        let rest = url.strip_prefix("https://").ok_or_else(bad)?;
        if rest.contains(['?', '#', ' ', '\n', '\r', '\0', '\t']) {
            return Err(bad());
        }
        let (auth, rest) = match rest.split_once('/') {
            Some((a, r)) => (a, r),
            None => (rest, ""),
        };
        let (user, host) = match auth.rsplit_once('@') {
            Some((u, h)) => (u, h),
            None => ("", auth),
        };
        let user = user.split(':').next().unwrap_or("");
        if host.is_empty() || host.contains([':', '@']) {
            return Err(bad());
        }
        let path = rest.trim_end_matches('/').to_owned();
        let host = host.to_ascii_lowercase();
        let scope = if path.is_empty() {
            format!("https://{host}")
        } else {
            format!("https://{host}/{path}")
        };
        Ok(Self {
            scope,
            host,
            path,
            username: if user.is_empty() { USERNAME } else { user }.to_owned(),
        })
    }

    /// The config key of the scoped helper.
    pub fn helper_key(&self) -> String {
        format!("credential.{}.helper", self.scope)
    }

    fn path_key(&self) -> String {
        format!("credential.{}.useHttpPath", self.scope)
    }
}

/// Anything that can run `git` with stdin; [`Git`] does, tests use a fake.
pub trait GitRun {
    /// Runs git (see [`Git::exec`]).
    ///
    /// # Errors
    /// See [`Git::exec`].
    fn exec(&self, args: &[&str], kind: Kind, stdin: Option<&[u8]>) -> Result<Output, VcsError>;
}

impl GitRun for Git {
    fn exec(&self, args: &[&str], kind: Kind, stdin: Option<&[u8]>) -> Result<Output, VcsError> {
        Git::exec(self, args, kind, stdin)
    }
}

/// Where the token is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Helper {
    /// `git credential-libsecret` (the desktop keyring).
    Libsecret,
    /// `git credential-store --file <path>` (plaintext, mode 0600).
    Store(PathBuf),
}

impl Helper {
    /// The value of `credential.<url>.helper`.
    pub fn config_value(&self) -> String {
        match self {
            Self::Libsecret => "libsecret".to_owned(),
            Self::Store(p) => format!(
                "store --file '{}'",
                p.display().to_string().replace('\'', "'\\''")
            ),
        }
    }

    /// Whether the token ends up in plain text.
    pub fn is_plaintext(&self) -> bool {
        matches!(self, Self::Store(_))
    }
}

/// `$XDG_STATE_HOME/yantt/git-credentials` (or `~/.local/state/...`).
pub fn store_path(xdg_state: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    let base = match xdg_state.filter(|p| p.is_absolute()) {
        Some(p) => p.to_path_buf(),
        None => home?.join(".local/state"),
    };
    Some(base.join("yantt/git-credentials"))
}

/// [`store_path`] from the process environment.
pub fn default_store_path() -> Option<PathBuf> {
    let x = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from);
    let h = std::env::var_os("HOME").map(PathBuf::from);
    store_path(x.as_deref(), h.as_deref())
}

/// Picks the libsecret helper if a lookup through it works, else the store
/// file `store`. The helper can be installed while no Secret Service answers on
/// the session bus (a KDE desktop without the KWallet bridge): a token handed
/// to it would then be lost, so a probe lookup decides, not the helper's mere
/// presence.
pub fn detect(git: &dyn GitRun, store: PathBuf) -> Helper {
    // A missing entry is not an error; a missing helper or keyring service is.
    let probe = b"protocol=https\nhost=yantt-probe.invalid\n\n";
    match git.exec(&["credential-libsecret", "get"], Kind::Local, Some(probe)) {
        Ok(o) if o.code == 0 => Helper::Libsecret,
        _ => Helper::Store(store),
    }
}

/// Creates the store file with mode 0600 (and its directory with 0700).
///
/// # Errors
/// File system errors.
pub fn ensure_store_file(path: &Path) -> Result<(), VcsError> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
    if let Some(dir) = path.parent() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(())
}

/// Prepares the helper (creates the store file if needed).
///
/// # Errors
/// File system errors.
pub fn prepare(helper: &Helper) -> Result<(), VcsError> {
    match helper {
        Helper::Store(p) => ensure_store_file(p),
        Helper::Libsecret => Ok(()),
    }
}

/// `-c` pairs that make one command use `helper` for Overleaf and no other
/// helper (the empty value resets the list). They hold no secret.
pub fn helper_args(helper: &Helper, target: &Target) -> Vec<String> {
    let key = target.helper_key();
    let mut a = vec![
        "-c".into(),
        "credential.helper=".into(),
        "-c".into(),
        format!("{key}="),
        "-c".into(),
        format!("{key}={}", helper.config_value()),
    ];
    if !target.path.is_empty() {
        a.extend(["-c".into(), format!("{}=true", target.path_key())]);
    }
    a
}

/// Overwrites the buffer of `s` (best effort, no new dependency).
pub fn wipe(s: String) {
    let mut b = s.into_bytes();
    b.fill(0);
    std::hint::black_box(&b);
}

fn payload(target: &Target, token: Option<&str>) -> String {
    let mut s = format!("protocol=https\nhost={}\n", target.host);
    if !target.path.is_empty() {
        s.push_str(&format!("path={}\n", target.path));
    }
    s.push_str(&format!("username={}\n", target.username));
    if let Some(t) = token {
        s.push_str("password=");
        s.push_str(t);
        s.push('\n');
    }
    s.push('\n');
    s
}

fn run_cred(
    git: &dyn GitRun,
    helper: &Helper,
    target: &Target,
    action: &str,
    token: Option<&str>,
) -> Result<(), VcsError> {
    let mut args = helper_args(helper, target);
    args.extend(["credential".to_owned(), action.to_owned()]);
    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    let body = payload(target, token);
    let r = git.exec(&argv, Kind::Local, Some(body.as_bytes()));
    wipe(body);
    let o = r?;
    if o.code == 0 {
        Ok(())
    } else {
        Err(VcsError::Config(format!("git credential {action} failed")))
    }
}

/// Stores the token for `target` through `helper`; the token travels on stdin only.
///
/// # Errors
/// A token with line breaks or NUL, or git failure.
pub fn approve(
    git: &dyn GitRun,
    helper: &Helper,
    target: &Target,
    token: &str,
) -> Result<(), VcsError> {
    if token.is_empty() || token.contains(['\n', '\r', '\0']) {
        return Err(VcsError::Config(
            "the token is empty or has line breaks".into(),
        ));
    }
    prepare(helper)?;
    run_cred(git, helper, target, "approve", Some(token))
}

/// Forgets the stored credential of `target` (after a failed authentication).
///
/// # Errors
/// git failure.
pub fn reject(git: &dyn GitRun, helper: &Helper, target: &Target) -> Result<(), VcsError> {
    run_cred(git, helper, target, "reject", None)
}

/// Makes the repository `git` use `helper` for `target`: repo-local, scoped,
/// idempotent. Writes no secret.
///
/// # Errors
/// git failure.
pub fn configure(git: &dyn GitRun, helper: &Helper, target: &Target) -> Result<(), VcsError> {
    let key = target.helper_key();
    let key = key.as_str();
    // Exit code 5 (nothing to unset) is fine.
    git.exec(
        &["config", "--local", "--unset-all", key],
        Kind::Local,
        None,
    )?;
    let value = helper.config_value();
    let mut steps: Vec<Vec<&str>> = vec![
        vec!["config", "--local", key, ""],
        vec!["config", "--local", "--add", key, &value],
    ];
    let path_key = target.path_key();
    if !target.path.is_empty() {
        steps.push(vec!["config", "--local", &path_key, "true"]);
    }
    for args in &steps {
        let o = git.exec(args, Kind::Local, None)?;
        if o.code != 0 {
            return Err(VcsError::Config(
                "cannot write the credential helper".into(),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    type Call = (Vec<String>, Option<Vec<u8>>);

    #[derive(Default)]
    struct Fake {
        calls: RefCell<Vec<Call>>,
        stderr: String,
        code: i32,
    }

    impl GitRun for Fake {
        fn exec(&self, a: &[&str], _: Kind, s: Option<&[u8]>) -> Result<Output, VcsError> {
            self.calls.borrow_mut().push((
                a.iter().map(|x| (*x).to_owned()).collect(),
                s.map(<[u8]>::to_vec),
            ));
            Ok(Output {
                code: self.code,
                stdout: Vec::new(),
                stderr: self.stderr.clone(),
            })
        }
    }

    #[test]
    fn approve_sends_token_on_stdin_only() {
        let f = Fake::default();
        approve(&f, &Helper::Libsecret, &Target::overleaf(), "s3cret-token").unwrap();
        let calls = f.calls.borrow();
        let (argv, stdin) = &calls[0];
        assert!(!argv.join(" ").contains("s3cret-token"));
        assert_eq!(argv[argv.len() - 2..], ["credential", "approve"]);
        let key = Target::overleaf().helper_key();
        assert_eq!(key, "credential.https://git.overleaf.com.helper");
        assert!(argv.contains(&format!("{key}=libsecret")));
        assert!(argv.contains(&format!("{key}=")));
        assert_eq!(
            String::from_utf8(stdin.clone().unwrap()).unwrap(),
            "protocol=https\nhost=git.overleaf.com\nusername=git\npassword=s3cret-token\n\n"
        );
    }

    #[test]
    fn bad_tokens_are_refused() {
        let f = Fake::default();
        for t in ["", "a\nhost=evil", "a\rb", "a\0b"] {
            assert!(approve(&f, &Helper::Libsecret, &Target::overleaf(), t).is_err());
        }
        assert!(f.calls.borrow().is_empty());
    }

    #[test]
    fn configure_resets_then_sets() {
        let f = Fake::default();
        configure(
            &f,
            &Helper::Store(PathBuf::from("/s/it's")),
            &Target::overleaf(),
        )
        .unwrap();
        let key = Target::overleaf().helper_key();
        let key = key.as_str();
        let calls = f.calls.borrow();
        let c: Vec<_> = calls.iter().map(|(a, _)| a.clone()).collect();
        assert_eq!(c[0], ["config", "--local", "--unset-all", key]);
        assert_eq!(c[1], ["config", "--local", key, ""]);
        assert_eq!(c[2][..4], ["config", "--local", "--add", key]);
        assert_eq!(c[2][4], "store --file '/s/it'\\''s'");
        assert!(calls.iter().all(|(_, s)| s.is_none()));
    }

    #[test]
    fn https_targets_are_scoped_to_the_repository() {
        let t = Target::https("https://alice@Example.org/team/repo.git").unwrap();
        assert_eq!(
            t.helper_key(),
            "credential.https://example.org/team/repo.git.helper"
        );
        let f = Fake::default();
        approve(&f, &Helper::Libsecret, &t, "tok").unwrap();
        let calls = f.calls.borrow();
        let (argv, stdin) = &calls[0];
        assert!(
            argv.contains(
                &"credential.https://example.org/team/repo.git.useHttpPath=true".to_owned()
            )
        );
        assert_eq!(
            String::from_utf8(stdin.clone().unwrap()).unwrap(),
            "protocol=https\nhost=example.org\npath=team/repo.git\nusername=alice\npassword=tok\n\n"
        );
        assert_eq!(Target::https("https://h/x").unwrap().username, "git");
        for bad in [
            "http://h/x",
            "ssh://h/x",
            "file:///x",
            "https://",
            "https://h:1/x",
            "https://h/x?y",
        ] {
            assert!(Target::https(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn detection() {
        // A working keyring: the lookup finds nothing and exits 0.
        let f = Fake::default();
        assert_eq!(detect(&f, "/x".into()), Helper::Libsecret);
        assert_eq!(f.calls.borrow()[0].0, ["credential-libsecret", "get"]);
        // Helper installed, but no Secret Service on the bus.
        let f = Fake {
            stderr:
                "CRITICAL **: lookup failed: GDBus.Error:org.freedesktop.DBus.Error.ServiceUnknown"
                    .into(),
            code: 1,
            ..Fake::default()
        };
        assert_eq!(detect(&f, "/x".into()), Helper::Store("/x".into()));
        let f = Fake {
            stderr: "git: 'credential-libsecret' is not a git command.".into(),
            code: 1,
            ..Fake::default()
        };
        assert_eq!(detect(&f, "/x".into()), Helper::Store("/x".into()));
    }

    #[test]
    fn store_locations() {
        let abs = Path::new("/state");
        assert_eq!(
            store_path(Some(abs), Some(Path::new("/h"))).unwrap(),
            Path::new("/state/yantt/git-credentials")
        );
        assert_eq!(
            store_path(Some(Path::new("rel")), Some(Path::new("/h"))).unwrap(),
            Path::new("/h/.local/state/yantt/git-credentials")
        );
        assert!(store_path(None, None).is_none());
    }

    #[test]
    fn store_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("state/yantt/git-credentials");
        ensure_store_file(&p).unwrap();
        ensure_store_file(&p).unwrap();
        let mode = |q: &Path| std::fs::metadata(q).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&p), 0o600);
        assert_eq!(mode(p.parent().unwrap()), 0o700);
        // Even a loose existing file is tightened.
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        ensure_store_file(&p).unwrap();
        assert_eq!(mode(&p), 0o600);
    }
}
