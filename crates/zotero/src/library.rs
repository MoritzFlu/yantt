//! The stateful layer: memory, disk cache, export file and live Zotero.

use crate::model::{Entry, Source, ZError};
use crate::{Client, cache, fuzzy, parse};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Settings of a [`Library`] (`[zotero]` of `config.toml`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryConfig {
    /// Base URL of Zotero's local server.
    pub url: String,
    /// Better BibTeX auto-export file (CSL-JSON or BibTeX) used when Zotero is not running.
    pub export_path: Option<PathBuf>,
    /// Cache file; `None` keeps the result in memory only.
    pub cache_path: Option<PathBuf>,
    pub timeout: Duration,
    pub bulk_timeout: Duration,
}

impl LibraryConfig {
    /// Defaults: the standard URL, the XDG cache file, 1 s and 10 s timeouts.
    #[must_use]
    pub fn new(url: &str, export_path: Option<PathBuf>) -> Self {
        Self {
            url: url.to_owned(),
            export_path,
            cache_path: cache::default_path(),
            timeout: Duration::from_secs(1),
            bulk_timeout: Duration::from_secs(10),
        }
    }
}

/// A search answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub entries: Vec<Entry>,
    pub source: Source,
    /// The last attempt to reach Zotero failed.
    pub offline: bool,
}

#[derive(Default)]
struct State {
    cfg: Option<LibraryConfig>,
    entries: Vec<Entry>,
    source: Option<Source>,
    loaded: bool,
    /// Result of the last attempt to fetch from Zotero.
    online: Option<bool>,
    refreshing: bool,
    last_attempt: Option<Instant>,
}

/// Entries from every source, with background refresh. Share it in an `Arc`.
pub struct Library {
    state: Mutex<State>,
}

fn lock(m: &Mutex<State>) -> MutexGuard<'_, State> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Library {
    #[must_use]
    pub fn new(cfg: LibraryConfig) -> Self {
        Self {
            state: Mutex::new(State {
                cfg: Some(cfg),
                ..State::default()
            }),
        }
    }

    /// Applies new settings; a changed URL or export file drops what was loaded.
    pub fn configure(&self, cfg: LibraryConfig) {
        let mut s = lock(&self.state);
        if s.cfg.as_ref() != Some(&cfg) {
            let keep = s.refreshing;
            *s = State {
                cfg: Some(cfg),
                refreshing: keep,
                ..State::default()
            };
        }
    }

    fn cfg(&self) -> LibraryConfig {
        lock(&self.state)
            .cfg
            .clone()
            .unwrap_or_else(|| LibraryConfig::new(crate::DEFAULT_URL, None))
    }

    fn client(&self) -> Client {
        let c = self.cfg();
        Client::with_timeouts(&c.url, c.timeout, c.bulk_timeout)
    }

    /// Loads memory from the disk cache, else from the export file (once).
    fn ensure_loaded(&self) {
        let cfg = {
            let s = lock(&self.state);
            if s.loaded {
                return;
            }
            s.cfg.clone()
        };
        let Some(cfg) = cfg else { return };
        let from_cache = cfg
            .cache_path
            .as_deref()
            .and_then(cache::load)
            .filter(|e| !e.is_empty())
            .map(|e| (e, Source::Cache));
        let loaded = from_cache.or_else(|| {
            let text = std::fs::read_to_string(cfg.export_path.as_deref()?).ok()?;
            let e = parse::export_entries(&text);
            (!e.is_empty()).then_some((e, Source::Export))
        });
        let mut s = lock(&self.state);
        if s.loaded || s.cfg.as_ref() != Some(&cfg) {
            return;
        }
        s.loaded = true;
        if let Some((e, src)) = loaded {
            s.entries = e;
            s.source = Some(src);
        }
    }

    /// Whether any entries are known without asking Zotero.
    #[must_use]
    pub fn has_data(&self) -> bool {
        self.ensure_loaded();
        !lock(&self.state).entries.is_empty()
    }

    /// Fuzzy search over what is known right now; never touches the network.
    #[must_use]
    pub fn query(&self, query: &str, limit: usize) -> Answer {
        self.ensure_loaded();
        let s = lock(&self.state);
        Answer {
            entries: fuzzy(&s.entries, query, limit),
            source: s.source.unwrap_or(Source::Cache),
            offline: s.online == Some(false),
        }
    }

    /// The entry with this citation key from what is known right now.
    #[must_use]
    pub fn lookup(&self, citekey: &str) -> Option<Entry> {
        self.ensure_loaded();
        lock(&self.state)
            .entries
            .iter()
            .find(|e| e.citekey == citekey)
            .cloned()
    }

    /// Fetches the full result set from Zotero (blocking, bounded by the bulk
    /// timeout), stores it in the cache and replaces memory. A failure marks the
    /// library offline and keeps what was there.
    ///
    /// # Errors
    /// See [`ZError`].
    pub fn refresh(&self) -> Result<usize, ZError> {
        self.ensure_loaded();
        let (client, cache_path) = {
            let mut s = lock(&self.state);
            s.last_attempt = Some(Instant::now());
            let c = s
                .cfg
                .clone()
                .unwrap_or_else(|| LibraryConfig::new(crate::DEFAULT_URL, None));
            (
                Client::with_timeouts(&c.url, c.timeout, c.bulk_timeout),
                c.cache_path,
            )
        };
        let result = client.search("");
        let mut s = lock(&self.state);
        match result {
            Ok(entries) => {
                if let Some(p) = &cache_path
                    && let Err(e) = cache::store(p, &entries)
                {
                    eprintln!("yantt: cannot write {}: {e}", p.display());
                }
                let n = entries.len();
                s.entries = entries;
                s.source = Some(Source::Zotero);
                s.online = Some(true);
                Ok(n)
            }
            Err(e) => {
                s.online = Some(false);
                if s.source == Some(Source::Zotero) {
                    s.source = Some(Source::Cache);
                }
                Err(e)
            }
        }
    }

    /// Blocking [`Library::refresh`], unless one ran or started less than `min_gap` ago.
    /// Returns whether it ran.
    pub fn refresh_throttled(&self, min_gap: Duration) -> bool {
        if !self.claim_refresh(min_gap) {
            return false;
        }
        let _ = self.refresh();
        lock(&self.state).refreshing = false;
        true
    }

    /// Starts a background refresh unless one runs or ran less than `min_gap` ago;
    /// `done` is called after it finished (successful or not).
    pub fn refresh_in_background(
        self: &Arc<Self>,
        min_gap: Duration,
        done: impl FnOnce(bool) + Send + 'static,
    ) -> bool {
        self.ensure_loaded();
        if !self.claim_refresh(min_gap) {
            return false;
        }
        let me = Arc::clone(self);
        std::thread::spawn(move || {
            let ok = me.refresh().is_ok();
            lock(&me.state).refreshing = false;
            done(ok);
        });
        true
    }

    fn claim_refresh(&self, min_gap: Duration) -> bool {
        let mut s = lock(&self.state);
        if s.refreshing || s.last_attempt.is_some_and(|t| t.elapsed() < min_gap) {
            return false;
        }
        s.refreshing = true;
        true
    }

    /// PDF attachments of `citekey`, asked from Zotero.
    ///
    /// # Errors
    /// See [`ZError`].
    pub fn pdf_attachments(&self, citekey: &str) -> Result<Vec<crate::Attachment>, ZError> {
        Ok(self
            .client()
            .attachments(citekey)?
            .into_iter()
            .filter(crate::Attachment::is_pdf)
            .collect())
    }

    /// Entry for `citekey`: known data, else a live quick search for it.
    #[must_use]
    pub fn info(&self, citekey: &str) -> Option<Entry> {
        self.lookup(citekey).or_else(|| {
            self.client()
                .search(citekey)
                .ok()?
                .into_iter()
                .find(|e| e.citekey == citekey)
        })
    }
}
