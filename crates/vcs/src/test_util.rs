//! Test helpers: isolated git environment, temp repos, bare remotes.

use crate::ops::Repo;
use crate::run::{Git, Kind};
use std::path::{Path, PathBuf};

/// A temp dir with its own HOME; repos made through it ignore user/system config.
pub struct Sandbox {
    pub dir: tempfile::TempDir,
}

impl Sandbox {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("home")).unwrap();
        Self { dir }
    }

    pub fn git(&self, path: &Path) -> Git {
        let home = self.dir.path().join("home");
        let date = "2024-01-01T12:00:00+00:00";
        Git::new(path)
            .env("HOME", home.display().to_string())
            .env(
                "XDG_CONFIG_HOME",
                home.join(".config").display().to_string(),
            )
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Test Author")
            .env("GIT_AUTHOR_EMAIL", "author@example.com")
            .env("GIT_AUTHOR_DATE", date)
            .env("GIT_COMMITTER_NAME", "Test Committer")
            .env("GIT_COMMITTER_EMAIL", "committer@example.com")
            .env("GIT_COMMITTER_DATE", date)
    }

    fn setup(&self, path: &Path, identity: bool) -> Repo {
        std::fs::create_dir_all(path).unwrap();
        let r = Repo::new(self.git(path));
        r.git()
            .run(&["init", "-q", "-b", "main"], Kind::Local, None)
            .unwrap();
        if identity {
            r.git()
                .run(&["config", "user.name", "T"], Kind::Local, None)
                .unwrap();
            r.git()
                .run(
                    &["config", "user.email", "t@example.com"],
                    Kind::Local,
                    None,
                )
                .unwrap();
        }
        r
    }

    pub fn init(&self, name: &str) -> Repo {
        self.setup(&self.dir.path().join(name), true)
    }

    pub fn init_at(&self, path: &Path) -> Repo {
        self.setup(path, true)
    }

    pub fn init_no_identity(&self, name: &str) -> Repo {
        self.setup(&self.dir.path().join(name), false)
    }

    /// A bare repository; returns its file:// URL.
    pub fn bare(&self, name: &str) -> String {
        let p = self.dir.path().join(name);
        self.git(self.dir.path())
            .run(
                &[
                    "init",
                    "-q",
                    "--bare",
                    "-b",
                    "main",
                    &p.display().to_string(),
                ],
                Kind::Local,
                None,
            )
            .unwrap();
        // Blobless clones (`--filter=blob:none`) need the server to allow them.
        self.git(&p)
            .run(
                &["config", "uploadpack.allowFilter", "true"],
                Kind::Local,
                None,
            )
            .unwrap();
        format!("file://{}", p.display())
    }

    /// Clones `url` into `name` with identity configured.
    pub fn clone_of(&self, url: &str, name: &str) -> Repo {
        let p: PathBuf = self.dir.path().join(name);
        self.git(self.dir.path())
            .run(
                &["clone", "-q", url, &p.display().to_string()],
                Kind::Local,
                None,
            )
            .unwrap();
        let r = Repo::new(self.git(&p));
        r.git()
            .run(&["config", "user.name", "T"], Kind::Local, None)
            .unwrap();
        r.git()
            .run(
                &["config", "user.email", "t@example.com"],
                Kind::Local,
                None,
            )
            .unwrap();
        r
    }
}

impl Default for Sandbox {
    fn default() -> Self {
        Self::new()
    }
}
