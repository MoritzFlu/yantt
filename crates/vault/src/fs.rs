//! Filesystem seam: all vault file access goes through [`Fs`].

use std::collections::BTreeMap;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};
use yantt_core_types::{PathError, VaultPath};

/// Directory entry returned by `Fs::list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// File name (not a full path).
    pub name: String,
    /// Whether the entry is a directory.
    pub is_dir: bool,
}

/// All file access of the vault goes through this trait so tests can inject faults.
pub trait Fs: Send + Sync {
    /// Read the whole file.
    fn read(&self, p: &Path) -> io::Result<Vec<u8>>;
    /// Replace `p` atomically: content is either the old or the new bytes, never partial.
    fn write_atomic(&self, p: &Path, data: &[u8]) -> io::Result<()>;
    /// Create `p` only if it does not exist (O_EXCL). Returns Ok(false) if it existed.
    fn create_new(&self, p: &Path, data: &[u8]) -> io::Result<bool>;
    /// Create a directory and all its parents.
    fn create_dir_all(&self, p: &Path) -> io::Result<()>;
    /// Sorted by name; skips entries whose name is not UTF-8.
    fn list(&self, dir: &Path) -> io::Result<Vec<Entry>>;
    /// Whether `p` exists.
    fn exists(&self, p: &Path) -> bool;
    /// Absolute path of `p` under `root`, or `Escapes` if it would leave `root`
    /// through a symlink. Call before creating anything below `root`.
    /// `RealFs` canonicalises via [`VaultPath::resolve`]; `MemFs` has no
    /// symlinks and only joins the paths.
    fn guard(&self, root: &Path, p: &VaultPath) -> Result<PathBuf, PathError>;
}

const TMP_PREFIX: &str = ".yantt-tmp-";

/// The real filesystem.
#[derive(Debug, Default, Clone, Copy)]
pub struct RealFs;

impl Fs for RealFs {
    fn read(&self, p: &Path) -> io::Result<Vec<u8>> {
        std::fs::read(p)
    }

    fn write_atomic(&self, p: &Path, data: &[u8]) -> io::Result<()> {
        let dir = p
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut tmp = tempfile::Builder::new()
            .prefix(TMP_PREFIX)
            .tempfile_in(dir)?;
        tmp.write_all(data)?;
        match std::fs::metadata(p) {
            Ok(m) => tmp.as_file().set_permissions(m.permissions())?,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                // Notes are created with mode 0644 (tempfile defaults to 0600).
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    tmp.as_file()
                        .set_permissions(std::fs::Permissions::from_mode(0o644))?;
                }
            }
            Err(e) => return Err(e),
        }
        tmp.as_file().sync_all()?;
        #[cfg(feature = "fault-inject")]
        if std::env::var_os("YANTT_FAULT_ABORT_BEFORE_RENAME").is_some() {
            std::process::abort();
        }
        tmp.persist(p).map_err(|e| e.error)?;
        match std::fs::File::open(dir).and_then(|d| d.sync_all()) {
            Err(e) if e.kind() != ErrorKind::InvalidInput => Err(e),
            _ => Ok(()),
        }
    }

    fn create_new(&self, p: &Path, data: &[u8]) -> io::Result<bool> {
        let mut f = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(p)
        {
            Ok(f) => f,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => return Ok(false),
            Err(e) => return Err(e),
        };
        f.write_all(data)?;
        f.sync_all()?;
        Ok(true)
    }

    fn create_dir_all(&self, p: &Path) -> io::Result<()> {
        std::fs::create_dir_all(p)
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<Entry>> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(dir)? {
            let e = e?;
            let Ok(name) = e.file_name().into_string() else {
                continue;
            };
            let ft = e.file_type()?;
            let is_dir = if ft.is_symlink() {
                std::fs::metadata(e.path()).is_ok_and(|m| m.is_dir())
            } else {
                ft.is_dir()
            };
            out.push(Entry { name, is_dir });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    fn exists(&self, p: &Path) -> bool {
        p.exists()
    }

    fn guard(&self, root: &Path, p: &VaultPath) -> Result<PathBuf, PathError> {
        p.resolve(root)
    }
}

/// Delete leftover `.yantt-tmp-*` files in `dir` older than 60 s; returns how many.
pub fn remove_stray_temps(dir: &Path) -> io::Result<usize> {
    let mut n = 0;
    let now = SystemTime::now();
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        if !e.file_name().to_string_lossy().starts_with(TMP_PREFIX) {
            continue;
        }
        let md = e.metadata()?;
        if !md.is_file() {
            continue;
        }
        let age = now.duration_since(md.modified()?).unwrap_or_default();
        if age > Duration::from_secs(60) {
            std::fs::remove_file(e.path())?;
            n += 1;
        }
    }
    Ok(n)
}

#[derive(Debug, Clone)]
enum Node {
    File(Vec<u8>),
    Dir,
}

/// Fault to inject into [`MemFs::write_atomic`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Write fails; old content is kept.
    FailWrite,
    /// Simulated crash before the rename; old content is kept.
    FailBeforeRename,
}

/// In-memory filesystem with fault injection, for tests.
#[derive(Debug)]
pub struct MemFs {
    nodes: Mutex<BTreeMap<PathBuf, Node>>,
    fault: Mutex<Option<Fault>>,
}

impl Default for MemFs {
    fn default() -> Self {
        Self::new()
    }
}

fn not_found(p: &Path) -> io::Error {
    io::Error::new(ErrorKind::NotFound, format!("{}: not found", p.display()))
}

impl MemFs {
    /// Empty filesystem containing only the root directory.
    pub fn new() -> Self {
        let mut m = BTreeMap::new();
        m.insert(PathBuf::from("/"), Node::Dir);
        Self {
            nodes: Mutex::new(m),
            fault: Mutex::new(None),
        }
    }

    /// Set (or clear) the fault applied to subsequent `write_atomic` calls.
    pub fn inject(&self, f: Option<Fault>) {
        *self.fault.lock().unwrap() = f;
    }

    /// Snapshot of all files and their contents.
    pub fn files(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        self.nodes
            .lock()
            .unwrap()
            .iter()
            .filter_map(|(k, v)| match v {
                Node::File(d) => Some((k.clone(), d.clone())),
                Node::Dir => None,
            })
            .collect()
    }

    fn check_parent(nodes: &BTreeMap<PathBuf, Node>, p: &Path) -> io::Result<()> {
        let parent = p.parent().unwrap_or(Path::new("/"));
        let parent = if parent.as_os_str().is_empty() {
            Path::new("/")
        } else {
            parent
        };
        match nodes.get(parent) {
            Some(Node::Dir) => Ok(()),
            _ => Err(not_found(parent)),
        }
    }
}

impl Fs for MemFs {
    fn read(&self, p: &Path) -> io::Result<Vec<u8>> {
        match self.nodes.lock().unwrap().get(p) {
            Some(Node::File(d)) => Ok(d.clone()),
            Some(Node::Dir) => Err(io::Error::other("is a directory")),
            None => Err(not_found(p)),
        }
    }

    fn write_atomic(&self, p: &Path, data: &[u8]) -> io::Result<()> {
        let fault = *self.fault.lock().unwrap();
        let mut nodes = self.nodes.lock().unwrap();
        Self::check_parent(&nodes, p)?;
        if fault.is_some() {
            return Err(io::Error::other("injected fault"));
        }
        if matches!(nodes.get(p), Some(Node::Dir)) {
            return Err(io::Error::other("is a directory"));
        }
        nodes.insert(p.to_path_buf(), Node::File(data.to_vec()));
        Ok(())
    }

    fn create_new(&self, p: &Path, data: &[u8]) -> io::Result<bool> {
        let mut nodes = self.nodes.lock().unwrap();
        Self::check_parent(&nodes, p)?;
        if nodes.contains_key(p) {
            return Ok(false);
        }
        nodes.insert(p.to_path_buf(), Node::File(data.to_vec()));
        Ok(true)
    }

    fn create_dir_all(&self, p: &Path) -> io::Result<()> {
        let mut nodes = self.nodes.lock().unwrap();
        for a in p.ancestors() {
            if a.as_os_str().is_empty() {
                continue;
            }
            match nodes.get(a) {
                Some(Node::File(_)) => return Err(io::Error::other("not a directory")),
                Some(Node::Dir) => {}
                None => {
                    nodes.insert(a.to_path_buf(), Node::Dir);
                }
            }
        }
        Ok(())
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<Entry>> {
        let nodes = self.nodes.lock().unwrap();
        if !matches!(nodes.get(dir), Some(Node::Dir)) {
            return Err(not_found(dir));
        }
        let mut out: Vec<Entry> = nodes
            .iter()
            .filter(|(k, _)| k.parent() == Some(dir) && k.as_path() != dir)
            .filter_map(|(k, v)| {
                Some(Entry {
                    name: k.file_name()?.to_str()?.to_owned(),
                    is_dir: matches!(v, Node::Dir),
                })
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    fn exists(&self, p: &Path) -> bool {
        self.nodes.lock().unwrap().contains_key(p)
    }

    fn guard(&self, root: &Path, p: &VaultPath) -> Result<PathBuf, PathError> {
        Ok(p.to_path(root))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::fs::File;
    use std::os::unix::fs::PermissionsExt;
    use tempfile::TempDir;

    fn mode(p: &Path) -> u32 {
        std::fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn write_new_file() {
        let d = TempDir::new().unwrap();
        let p = d.path().join("a.md");
        RealFs.write_atomic(&p, b"hello").unwrap();
        assert_eq!(RealFs.read(&p).unwrap(), b"hello");
        assert_eq!(mode(&p), 0o644);
    }

    #[test]
    fn overwrite_keeps_permissions() {
        let d = TempDir::new().unwrap();
        let p = d.path().join("a.md");
        std::fs::write(&p, b"old").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
        RealFs.write_atomic(&p, b"new").unwrap();
        assert_eq!(RealFs.read(&p).unwrap(), b"new");
        assert_eq!(mode(&p), 0o600);
    }

    #[test]
    fn no_stray_temps() {
        let d = TempDir::new().unwrap();
        let p = d.path().join("a.md");
        RealFs.write_atomic(&p, b"x").unwrap();
        RealFs.write_atomic(&p, b"y").unwrap();
        let names: Vec<_> = RealFs
            .list(d.path())
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, vec!["a.md"]);
    }

    #[test]
    fn create_new_once() {
        let d = TempDir::new().unwrap();
        let p = d.path().join("a.md");
        assert!(RealFs.create_new(&p, b"one").unwrap());
        assert!(!RealFs.create_new(&p, b"two").unwrap());
        assert_eq!(RealFs.read(&p).unwrap(), b"one");
    }

    #[test]
    fn list_sorted_and_errors() {
        let d = TempDir::new().unwrap();
        std::fs::write(d.path().join("b"), b"").unwrap();
        std::fs::create_dir(d.path().join("c")).unwrap();
        std::fs::write(d.path().join("a"), b"").unwrap();
        let l = RealFs.list(d.path()).unwrap();
        let got: Vec<_> = l.iter().map(|e| (e.name.as_str(), e.is_dir)).collect();
        assert_eq!(got, vec![("a", false), ("b", false), ("c", true)]);
        assert!(RealFs.list(&d.path().join("nope")).is_err());
    }

    #[test]
    fn stray_temps_removed() {
        let d = TempDir::new().unwrap();
        let old = d.path().join(".yantt-tmp-old");
        let fresh = d.path().join(".yantt-tmp-fresh");
        let normal = d.path().join("note.md");
        for p in [&old, &fresh, &normal] {
            std::fs::write(p, b"x").unwrap();
        }
        let f = File::options().write(true).open(&old).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(120))
            .unwrap();
        assert_eq!(remove_stray_temps(d.path()).unwrap(), 1);
        assert!(!old.exists() && fresh.exists() && normal.exists());
    }

    #[test]
    fn memfs_basic() {
        let m = MemFs::new();
        let p = Path::new("/a.md");
        m.write_atomic(p, b"x").unwrap();
        assert_eq!(m.read(p).unwrap(), b"x");
        let e = m.write_atomic(Path::new("/nodir/a.md"), b"x").unwrap_err();
        assert_eq!(e.kind(), ErrorKind::NotFound);
    }

    #[test]
    fn memfs_faults() {
        let m = MemFs::new();
        let p = Path::new("/a.md");
        m.write_atomic(p, b"old").unwrap();
        for f in [Fault::FailWrite, Fault::FailBeforeRename] {
            m.inject(Some(f));
            assert!(m.write_atomic(p, b"new").is_err());
            assert_eq!(m.read(p).unwrap(), b"old");
        }
        m.inject(None);
        m.write_atomic(p, b"new").unwrap();
        assert_eq!(m.read(p).unwrap(), b"new");
    }

    proptest! {
        #[test]
        fn memfs_never_partial(steps in proptest::collection::vec(
            (proptest::collection::vec(any::<u8>(), 0..16), proptest::option::of(0..2usize)), 0..20))
        {
            let m = MemFs::new();
            let p = Path::new("/a.md");
            let mut prev: Option<Vec<u8>> = None;
            for (bytes, fault) in steps {
                m.inject(fault.map(|i| [Fault::FailWrite, Fault::FailBeforeRename][i]));
                let _ = m.write_atomic(p, &bytes);
                let now = m.read(p).ok();
                prop_assert!(now == prev || now.as_deref() == Some(bytes.as_slice()));
                prev = now;
            }
        }
    }
}
