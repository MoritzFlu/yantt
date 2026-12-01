//! Adds a git repository to a vault: clone, register in `.notes.toml`, hide it
//! from the vault's own backup. [`crate::overleaf::add`] is a thin wrapper.
//!
//! Never prompts: a token comes from the caller and goes to a credential
//! helper through stdin (see [`crate::cred`]).

use crate::cred::{self, Helper};
use crate::repo::RepoMap;
use crate::run::{Git, Kind as GitKind};
use crate::{Kind, Mode, VcsError, exclude};
use std::path::Path;
use std::sync::Arc;

/// Options of [`add`]; the default is the production behaviour.
#[derive(Clone)]
pub struct Opts {
    /// Makes the git runner for a directory.
    pub git: Arc<dyn Fn(&Path) -> Git + Send + Sync>,
    /// The credential helper (`None`: detect libsecret, else the store file).
    pub helper: Option<Helper>,
}

impl Default for Opts {
    fn default() -> Self {
        Self {
            git: Arc::new(|p: &Path| Git::new(p)),
            helper: None,
        }
    }
}

/// A token and the scope it is valid for.
pub struct Auth<'a> {
    /// Where the credential helper offers the token.
    pub target: cred::Target,
    /// The token (the password for git; never logged).
    pub token: &'a str,
}

/// What to add.
pub struct AddSpec<'a> {
    /// The clone URL.
    pub url: &'a str,
    /// Destination relative to the vault (checked by the caller to be a plain
    /// relative path; [`add`] refuses an existing one).
    pub dest_rel: &'a str,
    /// Optional token for an https remote.
    pub auth: Option<Auth<'a>>,
    /// Mode of the new repository.
    pub mode: Mode,
    /// Kind of the new repository.
    pub kind: Kind,
}

/// What [`add`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Added {
    /// Repo path relative to the vault.
    pub path: String,
    /// Warning to show to the user (plaintext token store).
    pub warning: Option<String>,
}

fn cfg(m: impl Into<String>) -> VcsError {
    VcsError::Config(m.into())
}

/// Whether a failure means "the remote did not accept our credentials".
pub fn is_auth_error(e: &VcsError) -> bool {
    matches!(e, VcsError::Git(g) if {
        let s = g.stderr_tail.to_lowercase();
        s.contains("authentication failed") || s.contains("401")
    })
}

fn mode_str(m: Mode) -> &'static str {
    match m {
        Mode::Backup => "backup",
        Mode::Shared => "shared",
    }
}

fn kind_str(k: Kind) -> &'static str {
    match k {
        Kind::Plain => "plain",
        Kind::Overleaf => "overleaf",
    }
}

/// Appends a `[[repo]]` table to `<root>/.notes.toml` and checks that the
/// result loads; on failure the old text is restored.
pub(crate) fn append_entry(root: &Path, rel: &str, mode: Mode, kind: Kind) -> Result<(), VcsError> {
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
    // `rel` is a slug or a validated path: no characters that need escaping.
    new.push_str(&format!(
        "[[repo]]\npath = \"{rel}\"\nmode = \"{}\"\nkind = \"{}\"\n",
        mode_str(mode),
        kind_str(kind)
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

/// Clones `spec.url` into `<vault>/<spec.dest_rel>` and registers it in
/// `.notes.toml`.
///
/// # Errors
/// An existing or registered path, git or file system failure. Overleaf
/// repositories map a refused access to [`VcsError::PremiumRequired`]. A failed
/// clone leaves nothing behind.
pub fn add(vault: &Path, spec: &AddSpec, opts: &Opts) -> Result<Added, VcsError> {
    let rel = spec.dest_rel;
    let dest = vault.join(rel);
    if dest.exists() || dest.symlink_metadata().is_ok() {
        return Err(cfg(format!("{rel} already exists")));
    }
    if RepoMap::load(vault, false)?
        .repos()
        .iter()
        .any(|r| r.path == Path::new(rel))
    {
        return Err(cfg(format!("{rel} is already a repository of this vault")));
    }
    let runner = (opts.git)(vault);
    let mut helper = None;
    let mut warning = None;
    if let Some(a) = &spec.auth {
        let h = match &opts.helper {
            Some(h) => h.clone(),
            None => {
                let store = cred::default_store_path()
                    .ok_or_else(|| cfg("cannot find a state directory for the token"))?;
                cred::detect(&runner, store)
            }
        };
        warning = h.is_plaintext().then(|| cred::PLAINTEXT_WARNING.to_owned());
        cred::approve(&runner, &h, &a.target, a.token)?;
        helper = Some(h);
    }
    // Directories this call creates on the way to `dest` (outermost first).
    let mut made: Vec<std::path::PathBuf> = Vec::new();
    {
        let mut missing = Vec::new();
        let mut cur = dest.parent();
        while let Some(p) = cur {
            if p == vault || p.exists() {
                break;
            }
            missing.push(p.to_path_buf());
            cur = p.parent();
        }
        missing.reverse();
        made.extend(missing);
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let hargs = match (&helper, &spec.auth) {
        (Some(h), Some(a)) => cred::helper_args(h, &a.target),
        _ => Vec::new(),
    };
    let mut args: Vec<&str> = hargs.iter().map(String::as_str).collect();
    let dest_s = dest.display().to_string();
    args.extend(["clone", "-q", "--", spec.url, &dest_s]);
    let cloned = runner.run(&args, GitKind::Network, None);
    let cleanup = || {
        let _ = std::fs::remove_dir_all(&dest);
        for d in made.iter().rev() {
            let _ = std::fs::remove_dir(d);
        }
    };
    if let Err(e) = cloned {
        cleanup();
        if is_auth_error(&e)
            && let (Some(h), Some(a)) = (&helper, &spec.auth)
        {
            let _ = cred::reject(&runner, h, &a.target);
        }
        return Err(e);
    }
    let finish = || -> Result<(), VcsError> {
        if let (Some(h), Some(a)) = (&helper, &spec.auth) {
            cred::configure(&(opts.git)(&dest), h, &a.target)?;
        }
        append_entry(vault, rel, spec.mode, spec.kind)?;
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
    Ok(Added {
        path: rel.to_owned(),
        warning,
    })
}
