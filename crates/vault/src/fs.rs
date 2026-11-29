//! Filesystem seam: all vault file access goes through [`Fs`].

use std::collections::BTreeMap;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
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
    /// As [`Fs::create_new`], with the content streamed from `src` (a partial file is
    /// removed on failure). The default reads everything into memory.
    fn create_new_from(&self, p: &Path, src: &mut dyn io::Read) -> io::Result<bool> {
        let mut data = Vec::new();
        src.read_to_end(&mut data)?;
        self.create_new(p, &data)
    }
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
    /// Writes `data` to a new temp file next to `target` (same dir, `TMP_PREFIX` name,
    /// permissions copied from target or 0644, fsynced). Returns its path.
    fn write_temp(&self, target: &Path, data: &[u8]) -> io::Result<PathBuf>;
    /// Atomically swaps the two directory entries (`renameat2` `RENAME_EXCHANGE`), then fsyncs the dir.
    /// Returns `ErrorKind::Unsupported` when the filesystem lacks the flag (`EINVAL`).
    fn exchange(&self, a: &Path, b: &Path) -> io::Result<()>;
    /// Renames `from` to `to` and fsyncs the dir. With `no_replace`, fails with
    /// `ErrorKind::AlreadyExists` if `to` exists (`RENAME_NOREPLACE`; fallback when
    /// unsupported: `hard_link` + `remove(from)`).
    fn rename(&self, from: &Path, to: &Path, no_replace: bool) -> io::Result<()>;
    /// Removes a file.
    fn remove(&self, p: &Path) -> io::Result<()>;
    /// Size and modification time (ns since epoch) of a file.
    fn stat(&self, p: &Path) -> io::Result<Stat>;
}

/// Size and modification time of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stat {
    /// Length in bytes.
    pub len: u64,
    /// Modification time in nanoseconds since the Unix epoch.
    pub mtime_ns: i128,
}

/// Prefix of the temp files written next to a note before they are swapped in.
pub const TMP_PREFIX: &str = ".yantt-tmp-";

/// Prefix of files that hold bytes displaced by an exchange-save. They may contain
/// external text, so [`remove_stray_temps`] never deletes them.
pub const DISPLACED_PREFIX: &str = ".yantt-displaced-";

fn parent_dir(p: &Path) -> &Path {
    p.parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

fn sync_dir(dir: &Path) -> io::Result<()> {
    match std::fs::File::open(dir).and_then(|d| d.sync_all()) {
        Err(e) if e.kind() != ErrorKind::InvalidInput => Err(e),
        _ => Ok(()),
    }
}

fn errno_err(e: rustix::io::Errno) -> io::Error {
    io::Error::from_raw_os_error(e.raw_os_error())
}

/// Whether `e` means the filesystem or kernel lacks the `renameat2` flag in use:
/// `EINVAL`, `EOPNOTSUPP` (the same value as `ENOTSUP` on Linux) or `ENOSYS`.
fn flag_unsupported(e: rustix::io::Errno) -> bool {
    use rustix::io::Errno;
    matches!(e, Errno::INVAL | Errno::OPNOTSUPP | Errno::NOSYS)
}

/// `RENAME_NOREPLACE` fallback: link the new name, then drop the old one. The link
/// is what makes the move happen; if only the unlink fails, the target already
/// holds the bytes and the leftover old name (a `TMP_PREFIX` file when it came from
/// the save path) is harmless, so that is success.
fn link_then_unlink(
    link: impl FnOnce() -> io::Result<()>,
    unlink: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    link()?;
    if let Err(e) = unlink() {
        eprintln!("yantt: renamed by link, but cannot remove the old name: {e}");
    }
    Ok(())
}

/// The real filesystem.
#[derive(Debug, Default, Clone, Copy)]
pub struct RealFs;

impl Fs for RealFs {
    fn read(&self, p: &Path) -> io::Result<Vec<u8>> {
        std::fs::read(p)
    }

    fn write_atomic(&self, p: &Path, data: &[u8]) -> io::Result<()> {
        let tmp = self.write_temp(p, data)?;
        #[cfg(feature = "fault-inject")]
        if std::env::var_os("YANTT_FAULT_ABORT_BEFORE_RENAME").is_some() {
            std::process::abort();
        }
        if let Err(e) = self.rename(&tmp, p, false) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        Ok(())
    }

    fn write_temp(&self, target: &Path, data: &[u8]) -> io::Result<PathBuf> {
        let dir = parent_dir(target);
        let mut tmp = tempfile::Builder::new()
            .prefix(TMP_PREFIX)
            .tempfile_in(dir)?;
        let res = (|| {
            tmp.write_all(data)?;
            match std::fs::metadata(target) {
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
            tmp.as_file().sync_all()
        })();
        // On error the NamedTempFile drops and deletes the file.
        res?;
        let (_file, path) = tmp.keep().map_err(|e| e.error)?;
        Ok(path)
    }

    fn exchange(&self, a: &Path, b: &Path) -> io::Result<()> {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        match renameat_with(CWD, a, CWD, b, RenameFlags::EXCHANGE) {
            Ok(()) => {}
            Err(e) if flag_unsupported(e) => {
                return Err(io::Error::new(
                    ErrorKind::Unsupported,
                    "RENAME_EXCHANGE not supported by this filesystem",
                ));
            }
            Err(e) => return Err(errno_err(e)),
        }
        sync_dir(parent_dir(b))
    }

    fn rename(&self, from: &Path, to: &Path, no_replace: bool) -> io::Result<()> {
        if no_replace {
            use rustix::fs::{CWD, RenameFlags, renameat_with};
            match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
                Ok(()) => {}
                Err(e) if flag_unsupported(e) => link_then_unlink(
                    || std::fs::hard_link(from, to),
                    || std::fs::remove_file(from),
                )?,
                Err(e) => return Err(errno_err(e)),
            }
        } else {
            std::fs::rename(from, to)?;
        }
        sync_dir(parent_dir(to))?;
        if parent_dir(from) != parent_dir(to) {
            sync_dir(parent_dir(from))?;
        }
        Ok(())
    }

    fn remove(&self, p: &Path) -> io::Result<()> {
        std::fs::remove_file(p)
    }

    fn stat(&self, p: &Path) -> io::Result<Stat> {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::metadata(p)?;
        Ok(Stat {
            len: m.len(),
            mtime_ns: i128::from(m.mtime()) * 1_000_000_000 + i128::from(m.mtime_nsec()),
        })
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

    fn create_new_from(&self, p: &Path, src: &mut dyn io::Read) -> io::Result<bool> {
        let mut f = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(p)
        {
            Ok(f) => f,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => return Ok(false),
            Err(e) => return Err(e),
        };
        let r = io::copy(src, &mut f).and_then(|_| f.sync_all());
        if let Err(e) = r {
            drop(f);
            let _ = std::fs::remove_file(p);
            return Err(e);
        }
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
    File(Vec<u8>, u64),
    Dir,
}

/// Fault to inject into [`MemFs::write_atomic`] and the temp-file save path
/// (`FailWrite` fails `write_temp`, `FailBeforeRename` fails `exchange` and `rename`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Write fails; old content is kept.
    FailWrite,
    /// Simulated crash before the rename; old content is kept.
    FailBeforeRename,
    /// Reading a `TMP_PREFIX` file fails (an error after the swap of a save).
    FailTempRead,
}

/// Point at which a [`MemFs`] hook is called.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hook {
    /// Start of `exchange`, before anything is swapped.
    BeforeExchange,
    /// End of a successful `exchange`.
    AfterExchange,
    /// Start of `rename`, before anything is moved.
    BeforeRename,
}

/// Boxed hook closure.
pub type HookFn = Box<dyn FnMut(Hook, &MemFs) + Send>;

/// In-memory filesystem with fault injection, for tests.
pub struct MemFs {
    nodes: Mutex<BTreeMap<PathBuf, Node>>,
    fault: Mutex<Option<Fault>>,
    /// Global write counter; doubles as the deterministic mtime.
    clock: AtomicU64,
    exchange_ok: AtomicBool,
    hook: Mutex<Option<HookFn>>,
}

impl std::fmt::Debug for MemFs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MemFs")
            .field("nodes", &self.nodes)
            .finish_non_exhaustive()
    }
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
            clock: AtomicU64::new(0),
            exchange_ok: AtomicBool::new(true),
            hook: Mutex::new(None),
        }
    }

    /// Set (or clear) the fault applied to subsequent `write_atomic` calls.
    pub fn inject(&self, f: Option<Fault>) {
        *self.fault.lock().unwrap() = f;
    }

    /// Whether `exchange` works (default true); false makes it return `Unsupported`.
    pub fn set_exchange_supported(&self, yes: bool) {
        self.exchange_ok.store(yes, Ordering::SeqCst);
    }

    /// Installs (or clears) a hook called at the [`Hook`] points with no internal
    /// lock held, so it may write files (simulating an external agent).
    pub fn set_hook(&self, h: Option<HookFn>) {
        *self.hook.lock().unwrap() = h;
    }

    /// Plain overwrite for tests: like `write_atomic` without faults or hooks.
    ///
    /// # Panics
    /// If the parent directory does not exist.
    pub fn write(&self, p: &Path, data: &[u8]) {
        let mut nodes = self.nodes.lock().unwrap();
        Self::check_parent(&nodes, p).unwrap();
        let t = self.tick();
        nodes.insert(p.to_path_buf(), Node::File(data.to_vec(), t));
    }

    fn tick(&self) -> u64 {
        self.clock.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn call_hook(&self, h: Hook) {
        let taken = self.hook.lock().unwrap().take();
        if let Some(mut f) = taken {
            f(h, self);
            let mut slot = self.hook.lock().unwrap();
            if slot.is_none() {
                *slot = Some(f);
            }
        }
    }

    /// Snapshot of all files and their contents.
    pub fn files(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        self.nodes
            .lock()
            .unwrap()
            .iter()
            .filter_map(|(k, v)| match v {
                Node::File(d, _) => Some((k.clone(), d.clone())),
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
        let is_tmp = p
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with(TMP_PREFIX));
        if is_tmp && *self.fault.lock().unwrap() == Some(Fault::FailTempRead) {
            return Err(io::Error::other("injected fault"));
        }
        match self.nodes.lock().unwrap().get(p) {
            Some(Node::File(d, _)) => Ok(d.clone()),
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
        let t = self.tick();
        nodes.insert(p.to_path_buf(), Node::File(data.to_vec(), t));
        Ok(())
    }

    fn create_new(&self, p: &Path, data: &[u8]) -> io::Result<bool> {
        let mut nodes = self.nodes.lock().unwrap();
        Self::check_parent(&nodes, p)?;
        if nodes.contains_key(p) {
            return Ok(false);
        }
        let t = self.tick();
        nodes.insert(p.to_path_buf(), Node::File(data.to_vec(), t));
        Ok(true)
    }

    fn create_dir_all(&self, p: &Path) -> io::Result<()> {
        let mut nodes = self.nodes.lock().unwrap();
        for a in p.ancestors() {
            if a.as_os_str().is_empty() {
                continue;
            }
            match nodes.get(a) {
                Some(Node::File(..)) => return Err(io::Error::other("not a directory")),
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

    fn write_temp(&self, target: &Path, data: &[u8]) -> io::Result<PathBuf> {
        let fault = *self.fault.lock().unwrap();
        let mut nodes = self.nodes.lock().unwrap();
        Self::check_parent(&nodes, target)?;
        if fault == Some(Fault::FailWrite) {
            return Err(io::Error::other("injected fault"));
        }
        let t = self.tick();
        let dir = target.parent().unwrap_or(Path::new("/"));
        let tmp = dir.join(format!("{TMP_PREFIX}{t}"));
        nodes.insert(tmp.clone(), Node::File(data.to_vec(), t));
        Ok(tmp)
    }

    fn exchange(&self, a: &Path, b: &Path) -> io::Result<()> {
        self.call_hook(Hook::BeforeExchange);
        if !self.exchange_ok.load(Ordering::SeqCst) {
            return Err(io::Error::new(
                ErrorKind::Unsupported,
                "exchange unsupported",
            ));
        }
        if *self.fault.lock().unwrap() == Some(Fault::FailBeforeRename) {
            return Err(io::Error::other("injected fault"));
        }
        {
            let mut nodes = self.nodes.lock().unwrap();
            let na = nodes.get(a).cloned().ok_or_else(|| not_found(a))?;
            let nb = nodes.get(b).cloned().ok_or_else(|| not_found(b))?;
            nodes.insert(a.to_path_buf(), nb);
            nodes.insert(b.to_path_buf(), na);
        }
        self.call_hook(Hook::AfterExchange);
        Ok(())
    }

    fn rename(&self, from: &Path, to: &Path, no_replace: bool) -> io::Result<()> {
        self.call_hook(Hook::BeforeRename);
        if *self.fault.lock().unwrap() == Some(Fault::FailBeforeRename) {
            return Err(io::Error::other("injected fault"));
        }
        let mut nodes = self.nodes.lock().unwrap();
        Self::check_parent(&nodes, to)?;
        if no_replace && nodes.contains_key(to) {
            return Err(io::Error::new(
                ErrorKind::AlreadyExists,
                format!("{}: exists", to.display()),
            ));
        }
        if matches!(nodes.get(to), Some(Node::Dir)) {
            return Err(io::Error::other("is a directory"));
        }
        let n = nodes.remove(from).ok_or_else(|| not_found(from))?;
        nodes.insert(to.to_path_buf(), n);
        Ok(())
    }

    fn remove(&self, p: &Path) -> io::Result<()> {
        let mut nodes = self.nodes.lock().unwrap();
        match nodes.get(p) {
            Some(Node::File(..)) => {
                nodes.remove(p);
                Ok(())
            }
            Some(Node::Dir) => Err(io::Error::other("is a directory")),
            None => Err(not_found(p)),
        }
    }

    fn stat(&self, p: &Path) -> io::Result<Stat> {
        match self.nodes.lock().unwrap().get(p) {
            Some(Node::File(d, t)) => Ok(Stat {
                len: d.len() as u64,
                mtime_ns: i128::from(*t),
            }),
            Some(Node::Dir) => Err(io::Error::other("is a directory")),
            None => Err(not_found(p)),
        }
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
    fn displaced_files_survive_stray_cleanup() {
        let d = TempDir::new().unwrap();
        let disp = d
            .path()
            .join(format!("{DISPLACED_PREFIX}a.md-0123456789ab"));
        std::fs::write(&disp, b"external").unwrap();
        let f = File::options().write(true).open(&disp).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(3600))
            .unwrap();
        assert_eq!(remove_stray_temps(d.path()).unwrap(), 0);
        assert!(disp.exists());
    }

    fn exchange_contents(fs: &dyn Fs, a: &Path, b: &Path) {
        fs.exchange(a, b).unwrap();
        assert_eq!(fs.read(a).unwrap(), b"B");
        assert_eq!(fs.read(b).unwrap(), b"A");
    }

    #[test]
    fn exchange_swaps_contents() {
        let d = TempDir::new().unwrap();
        let (a, b) = (d.path().join("a"), d.path().join("b"));
        std::fs::write(&a, b"A").unwrap();
        std::fs::write(&b, b"B").unwrap();
        match RealFs.exchange(&a, &b) {
            Ok(()) => {
                assert_eq!(RealFs.read(&a).unwrap(), b"B");
                assert_eq!(RealFs.read(&b).unwrap(), b"A");
            }
            Err(e) => assert_eq!(e.kind(), ErrorKind::Unsupported),
        }
        let m = MemFs::new();
        m.write(Path::new("/a"), b"A");
        m.write(Path::new("/b"), b"B");
        exchange_contents(&m, Path::new("/a"), Path::new("/b"));
    }

    #[test]
    fn unsupported_errno_set() {
        use rustix::io::Errno;
        for e in [Errno::INVAL, Errno::OPNOTSUPP, Errno::NOTSUP, Errno::NOSYS] {
            assert!(flag_unsupported(e), "{e:?}");
        }
        for e in [Errno::NOENT, Errno::EXIST, Errno::ACCESS, Errno::XDEV] {
            assert!(!flag_unsupported(e), "{e:?}");
        }
    }

    #[test]
    fn link_fallback_survives_failed_unlink() {
        let e = || Err(io::Error::other("x"));
        assert!(link_then_unlink(|| Ok(()), || Ok(())).is_ok());
        assert!(link_then_unlink(|| Ok(()), e).is_ok());
        assert!(link_then_unlink(e, || panic!("must not unlink")).is_err());
    }

    #[test]
    fn exchange_missing_is_not_found() {
        let d = TempDir::new().unwrap();
        let a = d.path().join("a");
        std::fs::write(&a, b"A").unwrap();
        let e = RealFs.exchange(&a, &d.path().join("nope")).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::NotFound);
        let m = MemFs::new();
        m.write(Path::new("/a"), b"A");
        let e = m.exchange(Path::new("/a"), Path::new("/nope")).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::NotFound);
        m.set_exchange_supported(false);
        m.write(Path::new("/b"), b"B");
        let e = m.exchange(Path::new("/a"), Path::new("/b")).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Unsupported);
    }

    fn no_replace_fails(fs: &dyn Fs, a: &Path, b: &Path) {
        let e = fs.rename(a, b, true).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::AlreadyExists);
        assert_eq!(fs.read(a).unwrap(), b"A");
        assert_eq!(fs.read(b).unwrap(), b"B");
    }

    #[test]
    fn rename_no_replace() {
        let d = TempDir::new().unwrap();
        let (a, b) = (d.path().join("a"), d.path().join("b"));
        std::fs::write(&a, b"A").unwrap();
        std::fs::write(&b, b"B").unwrap();
        no_replace_fails(&RealFs, &a, &b);
        let c = d.path().join("c");
        RealFs.rename(&a, &c, true).unwrap();
        assert!(!a.exists());
        assert_eq!(RealFs.read(&c).unwrap(), b"A");
        RealFs.rename(&c, &b, false).unwrap();
        assert_eq!(RealFs.read(&b).unwrap(), b"A");
        let m = MemFs::new();
        m.write(Path::new("/a"), b"A");
        m.write(Path::new("/b"), b"B");
        no_replace_fails(&m, Path::new("/a"), Path::new("/b"));
    }

    #[test]
    fn write_temp_then_rename_equals_write_atomic() {
        let d = TempDir::new().unwrap();
        let (p, q) = (d.path().join("p"), d.path().join("q"));
        std::fs::write(&p, b"old").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::write(&q, b"old").unwrap();
        std::fs::set_permissions(&q, std::fs::Permissions::from_mode(0o600)).unwrap();
        let t = RealFs.write_temp(&p, b"new").unwrap();
        assert_eq!(t.parent(), p.parent());
        assert!(
            t.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(TMP_PREFIX)
        );
        RealFs.rename(&t, &p, false).unwrap();
        RealFs.write_atomic(&q, b"new").unwrap();
        assert_eq!(RealFs.read(&p).unwrap(), RealFs.read(&q).unwrap());
        assert_eq!(mode(&p), mode(&q));
        assert_eq!(RealFs.list(d.path()).unwrap().len(), 2);

        let m = MemFs::new();
        m.write(Path::new("/p"), b"old");
        let t = m.write_temp(Path::new("/p"), b"new").unwrap();
        m.rename(&t, Path::new("/p"), false).unwrap();
        assert_eq!(m.read(Path::new("/p")).unwrap(), b"new");
        assert_eq!(m.files().len(), 1);
    }

    #[test]
    fn memfs_hook_fires_and_can_write() {
        let m = MemFs::new();
        m.write(Path::new("/a"), b"A");
        m.write(Path::new("/b"), b"B");
        let seen = std::sync::Arc::new(Mutex::new(Vec::new()));
        let s2 = seen.clone();
        m.set_hook(Some(Box::new(move |h, fs| {
            s2.lock().unwrap().push(h);
            if h == Hook::BeforeExchange {
                fs.write(Path::new("/a"), b"agent");
            }
        })));
        m.exchange(Path::new("/a"), Path::new("/b")).unwrap();
        assert_eq!(m.read(Path::new("/b")).unwrap(), b"agent");
        assert_eq!(m.read(Path::new("/a")).unwrap(), b"B");
        m.rename(Path::new("/a"), Path::new("/c"), false).unwrap();
        assert_eq!(
            *seen.lock().unwrap(),
            vec![
                Hook::BeforeExchange,
                Hook::AfterExchange,
                Hook::BeforeRename
            ]
        );
    }

    #[test]
    fn stat_changes_on_write() {
        let d = TempDir::new().unwrap();
        let p = d.path().join("a");
        std::fs::write(&p, b"x").unwrap();
        let s1 = RealFs.stat(&p).unwrap();
        assert_eq!(s1.len, 1);
        std::fs::write(&p, b"xyz").unwrap();
        let f = File::options().write(true).open(&p).unwrap();
        f.set_modified(SystemTime::now() + Duration::from_secs(5))
            .unwrap();
        let s2 = RealFs.stat(&p).unwrap();
        assert_eq!(s2.len, 3);
        assert!(s2.mtime_ns > s1.mtime_ns);
        let m = MemFs::new();
        m.write(Path::new("/a"), b"x");
        let m1 = m.stat(Path::new("/a")).unwrap();
        m.write(Path::new("/a"), b"xy");
        let m2 = m.stat(Path::new("/a")).unwrap();
        assert_eq!((m1.len, m2.len), (1, 2));
        assert!(m2.mtime_ns > m1.mtime_ns);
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
