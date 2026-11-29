//! Credentials for Overleaf's git bridge.
//!
//! Overleaf accepts the user name `git` and an authentication token as the
//! password. The token goes to a credential helper through `git credential
//! approve` on stdin: never into argv, config files, the environment or logs.
//! The helper is scoped to `https://git.overleaf.com` so that no other remote
//! sees it; it is the libsecret helper if that works, else a `store` file of
//! mode 0600 in the state directory (plaintext: callers show the warning).

use crate::VcsError;
use crate::run::{Git, Kind, Output};
use std::path::{Path, PathBuf};

/// The Overleaf git host.
pub const HOST: &str = "git.overleaf.com";
/// The user name Overleaf expects.
pub const USERNAME: &str = "git";
/// The scoped helper key.
pub const HELPER_KEY: &str = "credential.https://git.overleaf.com.helper";
/// Warning for the plaintext fallback.
pub const PLAINTEXT_WARNING: &str = "no keyring helper (git-credential-libsecret) found: the Overleaf token is stored as plain text in a file readable only by you";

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

/// Picks the libsecret helper if `git credential-libsecret` exists, else the
/// store file `store`.
pub fn detect(git: &dyn GitRun, store: PathBuf) -> Helper {
    // The helper prints its usage and exits 1 when run without an action; a
    // missing one makes git say that it is not a git command.
    match git.exec(&["credential-libsecret"], Kind::Local, None) {
        Ok(o) if !o.stderr.contains("is not a git command") => Helper::Libsecret,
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
pub fn helper_args(helper: &Helper) -> Vec<String> {
    vec![
        "-c".into(),
        "credential.helper=".into(),
        "-c".into(),
        format!("{HELPER_KEY}="),
        "-c".into(),
        format!("{HELPER_KEY}={}", helper.config_value()),
    ]
}

/// Overwrites the buffer of `s` (best effort, no new dependency).
pub fn wipe(s: String) {
    let mut b = s.into_bytes();
    b.fill(0);
    std::hint::black_box(&b);
}

fn payload(token: Option<&str>) -> String {
    let mut s = format!("protocol=https\nhost={HOST}\nusername={USERNAME}\n");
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
    action: &str,
    token: Option<&str>,
) -> Result<(), VcsError> {
    let mut args = helper_args(helper);
    args.extend(["credential".to_owned(), action.to_owned()]);
    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    let body = payload(token);
    let r = git.exec(&argv, Kind::Local, Some(body.as_bytes()));
    wipe(body);
    let o = r?;
    if o.code == 0 {
        Ok(())
    } else {
        Err(VcsError::Config(format!("git credential {action} failed")))
    }
}

/// Stores the token for Overleaf through `helper`; the token travels on stdin only.
///
/// # Errors
/// A token with line breaks or NUL, or git failure.
pub fn approve(git: &dyn GitRun, helper: &Helper, token: &str) -> Result<(), VcsError> {
    if token.is_empty() || token.contains(['\n', '\r', '\0']) {
        return Err(VcsError::Config(
            "the token is empty or has line breaks".into(),
        ));
    }
    prepare(helper)?;
    run_cred(git, helper, "approve", Some(token))
}

/// Forgets the stored Overleaf credential (after a failed authentication).
///
/// # Errors
/// git failure.
pub fn reject(git: &dyn GitRun, helper: &Helper) -> Result<(), VcsError> {
    run_cred(git, helper, "reject", None)
}

/// Makes the repository `git` use `helper` for Overleaf: repo-local, scoped,
/// idempotent. Writes no secret.
///
/// # Errors
/// git failure.
pub fn configure(git: &dyn GitRun, helper: &Helper) -> Result<(), VcsError> {
    // Exit code 5 (nothing to unset) is fine.
    git.exec(
        &["config", "--local", "--unset-all", HELPER_KEY],
        Kind::Local,
        None,
    )?;
    let value = helper.config_value();
    let steps: [Vec<&str>; 2] = [
        vec!["config", "--local", HELPER_KEY, ""],
        vec!["config", "--local", "--add", HELPER_KEY, &value],
    ];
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
    }

    impl GitRun for Fake {
        fn exec(&self, a: &[&str], _: Kind, s: Option<&[u8]>) -> Result<Output, VcsError> {
            self.calls.borrow_mut().push((
                a.iter().map(|x| (*x).to_owned()).collect(),
                s.map(<[u8]>::to_vec),
            ));
            Ok(Output {
                code: 0,
                stdout: Vec::new(),
                stderr: self.stderr.clone(),
            })
        }
    }

    #[test]
    fn approve_sends_token_on_stdin_only() {
        let f = Fake::default();
        approve(&f, &Helper::Libsecret, "s3cret-token").unwrap();
        let calls = f.calls.borrow();
        let (argv, stdin) = &calls[0];
        assert!(!argv.join(" ").contains("s3cret-token"));
        assert_eq!(argv[argv.len() - 2..], ["credential", "approve"]);
        assert!(argv.contains(&format!("{HELPER_KEY}=libsecret")));
        assert!(argv.contains(&format!("{HELPER_KEY}=")));
        assert_eq!(
            String::from_utf8(stdin.clone().unwrap()).unwrap(),
            "protocol=https\nhost=git.overleaf.com\nusername=git\npassword=s3cret-token\n\n"
        );
    }

    #[test]
    fn bad_tokens_are_refused() {
        let f = Fake::default();
        for t in ["", "a\nhost=evil", "a\rb", "a\0b"] {
            assert!(approve(&f, &Helper::Libsecret, t).is_err());
        }
        assert!(f.calls.borrow().is_empty());
    }

    #[test]
    fn configure_resets_then_sets() {
        let f = Fake::default();
        configure(&f, &Helper::Store(PathBuf::from("/s/it's"))).unwrap();
        let calls = f.calls.borrow();
        let c: Vec<_> = calls.iter().map(|(a, _)| a.clone()).collect();
        assert_eq!(c[0], ["config", "--local", "--unset-all", HELPER_KEY]);
        assert_eq!(c[1], ["config", "--local", HELPER_KEY, ""]);
        assert_eq!(c[2][..4], ["config", "--local", "--add", HELPER_KEY]);
        assert_eq!(c[2][4], "store --file '/s/it'\\''s'");
        assert!(calls.iter().all(|(_, s)| s.is_none()));
    }

    #[test]
    fn detection() {
        let f = Fake {
            stderr: "usage: git-credential-libsecret <get|store|erase>".into(),
            ..Fake::default()
        };
        assert_eq!(detect(&f, "/x".into()), Helper::Libsecret);
        let f = Fake {
            stderr: "git: 'credential-libsecret' is not a git command.".into(),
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
