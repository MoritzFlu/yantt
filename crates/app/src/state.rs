//! Persisted application state and the shared in-memory state.

use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Instant;
use yantt_config::ConfigSnapshot;
use yantt_core_types::{ConfigPayload, CoreEvent};
use yantt_vault::Vault;
use yantt_vault::fs::{Fs, RealFs};

const VERSION: u32 = 1;

/// State kept across runs in `state.json`.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct Persisted {
    /// Format version (currently 1).
    pub version: u32,
    /// Last opened notes folder.
    pub vault: Option<PathBuf>,
    /// Selected theme id.
    pub theme: Option<String>,
    /// Vault roots whose root repository is opted in to automatic backup commits
    /// (D28).
    #[serde(default)]
    pub git_backup: Vec<PathBuf>,
    /// Absolute paths of `claude` programs the user agreed to run (D103).
    #[serde(default)]
    pub claude_confirmed: Vec<String>,
}

/// Default location of the state file.
pub fn default_state_file() -> PathBuf {
    dirs::state_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join(".local/state")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("yantt/state.json")
}

/// Loads the state; a missing, corrupt or foreign-version file yields defaults.
pub fn load(path: &Path) -> Persisted {
    let fresh = Persisted {
        version: VERSION,
        ..Persisted::default()
    };
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return fresh,
        Err(e) => {
            eprintln!("yantt: cannot read {}: {e}", path.display());
            return fresh;
        }
    };
    match serde_json::from_slice::<Persisted>(&bytes) {
        Ok(p) if p.version == VERSION => p,
        Ok(p) => {
            eprintln!("yantt: ignoring state file with version {}", p.version);
            fresh
        }
        Err(e) => {
            eprintln!("yantt: ignoring corrupt {}: {e}", path.display());
            fresh
        }
    }
}

/// Writes the state atomically, creating parent directories.
pub fn store(path: &Path, p: &Persisted) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        RealFs.create_dir_all(parent)?;
    }
    let data = serde_json::to_vec_pretty(&Persisted {
        version: VERSION,
        ..p.clone()
    })
    .map_err(io::Error::other)?;
    RealFs.write_atomic(path, &data)
}

/// Locks `m`, ignoring poisoning: a panic on another thread must not take every
/// later command down with it (the data behind these locks stays consistent).
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Reads the clipboard image as PNG bytes.
pub type ClipboardFn = fn() -> Result<Vec<u8>, String>;

/// Sends a core event to the UI.
pub type EmitFn = Arc<dyn Fn(CoreEvent) + Send + Sync>;

/// Mutable state behind the lock.
pub struct Inner {
    /// Persisted settings.
    pub persisted: Persisted,
    /// The open vault, if any.
    pub vault: Option<Vault<RealFs>>,
}

/// Shared application state.
///
/// M0 uses one mutex for the vault; per-document locks come in M1.
pub struct AppState {
    /// Location of `state.json`.
    pub state_file: PathBuf,
    /// Vault and settings.
    ///
    /// Saves serialise on this one lock in M0 (per-document locks are planned
    /// for M1). Slow work such as clipboard reads must happen before locking.
    pub inner: Mutex<Inner>,
    /// Metrics reported by the UI.
    pub metrics: Mutex<Vec<(String, f64)>>,
    /// Process start.
    pub started: Instant,
    /// Reads the clipboard image as PNG bytes (replaceable in tests).
    pub clipboard: Mutex<ClipboardFn>,
    /// Launches the file manager for "Show in File Manager" (replaceable in tests).
    pub(crate) opener: Mutex<Arc<dyn crate::reveal::Runner>>,
    /// Event sink; a no-op until `main` installs the Tauri emitter. Behind a lock
    /// because Tauri's handle only exists once the app is being set up.
    emit: Mutex<EmitFn>,
    /// File watcher of the open vault. Kept outside `inner` and replaced or dropped
    /// only while `inner` is not held: the watcher thread locks `inner`, and
    /// dropping a watcher waits for that thread.
    pub watcher: Mutex<Option<crate::watch::Watcher>>,
    /// Index of the open vault (built in the background, fed by the watcher).
    pub(crate) index: Mutex<Option<Arc<crate::indexer::IndexHost>>>,
    /// Socket server of the open vault, if one could be started.
    pub(crate) socket: Mutex<Option<crate::socket::SocketServer>>,
    /// Directory for sockets (`$XDG_RUNTIME_DIR`); `None` disables the socket.
    runtime_dir: Mutex<Option<PathBuf>>,
    /// Round trips to the UI for `yantt context`.
    pub(crate) context: crate::context::ContextBridge,
    /// Asset protocol scope bookkeeping.
    pub asset_scope: Mutex<crate::assets::AssetScope>,
    /// Paths with a re-check thread pending (at most one per path, so a file that
    /// is written all the time does not accumulate threads).
    pub(crate) rechecks: Mutex<std::collections::BTreeSet<yantt_core_types::VaultPath>>,
    /// The config directory (`config.toml`, `keymap.toml`, `themes/`, `user.css`).
    pub config_dir: PathBuf,
    /// The current (last good) user configuration.
    pub config: Mutex<ConfigSnapshot>,
    /// Watcher of the config directory (separate from the vault watcher).
    pub config_watcher: Mutex<Option<crate::config_watch::ConfigWatcher>>,
    /// Serialises read-modify-write cycles of `layouts.json`.
    pub(crate) layouts_io: Mutex<()>,
    /// Serialises all journal and seen-snapshot file I/O (compare-and-write,
    /// compare-and-delete, rekey).
    pub(crate) journal_io: Mutex<()>,
    /// Last saved state per journal key, so that late journal writes of a
    /// saved document do not revive its entry. Guarded by `journal_io`'s order
    /// of use (always taken while it is held).
    pub(crate) tombstones: Mutex<std::collections::HashMap<String, crate::journal::Tombstone>>,
    /// Origins of changes the app caused itself (socket writes), by path and the content
    /// they produced, until the
    /// watcher's handler reports the change (or they expire); see `origin`.
    pub(crate) origins: Mutex<
        std::collections::HashMap<
            (yantt_core_types::VaultPath, yantt_core_types::ContentHash),
            (yantt_core_types::ChangeOrigin, Instant),
        >,
    >,
    /// Origin of the last change reported per path, with the disk hash it produced
    /// (answers "who wrote this?" when a save is refused). Bounded.
    pub(crate) last_origins: Mutex<
        std::collections::HashMap<
            yantt_core_types::VaultPath,
            (
                yantt_core_types::ChangeOrigin,
                yantt_core_types::ContentHash,
            ),
        >,
    >,
    /// Recent change events for agents (`yantt log`).
    pub(crate) changes: crate::changelog::ChangeLog,
    /// Identifies this run of the app in journal entries.
    pub(crate) session: u64,
    /// Git integration: repository map, status cache, operation gate, scheduler.
    pub(crate) git: crate::git::GitHost,
    /// Integrated terminals.
    pub terminals: crate::terminal::Terminals,
    /// Tray icon state shared with the UI.
    pub tray: crate::tray::TrayState,
    /// Flush requests at the end of the session.
    pub(crate) session_end: crate::session::Session,
    /// Bibliography (Zotero) state.
    pub(crate) cite: crate::cite_cmds::CiteHost,
    /// Lint lane (runs after saves).
    pub(crate) lint: crate::lint_host::LintHost,
    /// Background jobs (user commands, plots, exports).
    pub runner: yantt_runner::Runner,
    /// Weak self reference for background threads.
    pub self_ref: Weak<AppState>,
}

impl AppState {
    /// Creates the state, loading `state_file` and the user config from the
    /// default config directory (`YANTT_CONFIG_DIR`, XDG).
    pub fn new(state_file: PathBuf) -> Arc<Self> {
        Self::with_config_dir(state_file, yantt_config::config_dir())
    }

    /// Creates the state for tests: the config directory is `config/` next to the
    /// state file, so the developer's real `~/.config/yantt` is never read.
    pub fn isolated(state_file: PathBuf) -> Arc<Self> {
        let config_dir = state_file.with_file_name("config");
        Self::with_config_dir(state_file, config_dir)
    }

    /// Creates the state with an explicit config directory.
    pub fn with_config_dir(state_file: PathBuf, config_dir: PathBuf) -> Arc<Self> {
        let persisted = load(&state_file);
        let config = yantt_config::load(&config_dir);
        Arc::new_cyclic(|me: &Weak<Self>| Self {
            state_file,
            inner: Mutex::new(Inner {
                persisted,
                vault: None,
            }),
            metrics: Mutex::new(Vec::new()),
            started: Instant::now(),
            clipboard: Mutex::new(crate::clipboard::read_clipboard_png),
            opener: Mutex::new(Arc::new(crate::reveal::RealRunner)),
            emit: Mutex::new(Arc::new(|_| {})),
            watcher: Mutex::new(None),
            index: Mutex::new(None),
            socket: Mutex::new(None),
            runtime_dir: Mutex::new(
                std::env::var_os("XDG_RUNTIME_DIR")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute()),
            ),
            context: crate::context::ContextBridge::default(),
            asset_scope: Mutex::new(crate::assets::AssetScope::default()),
            rechecks: Mutex::new(std::collections::BTreeSet::new()),
            config_dir,
            config: Mutex::new(config),
            config_watcher: Mutex::new(None),
            layouts_io: Mutex::new(()),
            journal_io: Mutex::new(()),
            tombstones: Mutex::new(std::collections::HashMap::new()),
            origins: Mutex::default(),
            last_origins: Mutex::default(),
            changes: crate::changelog::ChangeLog::default(),
            session: crate::journal::now_nanos(),
            git: crate::git::GitHost::default(),
            terminals: crate::terminal::Terminals::default(),
            tray: crate::tray::TrayState::default(),
            session_end: crate::session::Session::default(),
            cite: crate::cite_cmds::CiteHost::default(),
            lint: crate::lint_host::LintHost::default(),
            runner: {
                let me = me.clone();
                yantt_runner::Runner::new(Arc::new(move |job| {
                    if let Some(a) = me.upgrade() {
                        let emit = a.emitter();
                        emit(CoreEvent::Job { job });
                    }
                }))
            },
            self_ref: me.clone(),
        })
    }

    /// Re-reads the config directory (a file that fails to parse keeps its last
    /// good content) and stores the result.
    pub fn reload_config(&self) -> ConfigPayload {
        let prev = lock(&self.config).clone();
        let next = yantt_config::load_with(&self.config_dir, Some(&prev));
        let payload = next.to_payload();
        *lock(&self.config) = next;
        payload
    }

    /// Sets the directory for sockets (default `$XDG_RUNTIME_DIR`); `None` disables
    /// the socket. Takes effect when the next vault is opened.
    pub fn set_runtime_dir(&self, dir: Option<PathBuf>) {
        *lock(&self.runtime_dir) = dir;
    }

    pub(crate) fn runtime_dir(&self) -> Option<PathBuf> {
        lock(&self.runtime_dir).clone()
    }

    /// The index host of the open vault.
    pub fn index_host(&self) -> Option<Arc<crate::indexer::IndexHost>> {
        lock(&self.index).clone()
    }

    /// The index of the open vault once its first build has finished.
    pub fn index(&self) -> Option<Arc<yantt_index::Index>> {
        self.index_host()?.index()
    }

    /// Installs the event sink.
    pub fn set_emit(&self, f: EmitFn) {
        *lock(&self.emit) = f;
    }

    /// The current event sink (a handle that stays valid after `set_emit`
    /// replaces it, for use on background threads).
    pub fn emitter(&self) -> EmitFn {
        let slot = lock(&self.emit);
        Arc::clone(&slot)
    }

    /// Directory for conflict copies.
    pub fn conflicts_dir(&self) -> PathBuf {
        crate::displaced::conflicts_dir(&self.state_file)
    }

    /// The per-vault layouts file, next to the state file.
    pub fn layouts_file(&self) -> PathBuf {
        crate::layouts::layouts_file(&self.state_file)
    }

    /// Directory of journal files.
    pub fn journal_dir(&self) -> PathBuf {
        crate::journal::journal_dir(&self.state_file)
    }
}
