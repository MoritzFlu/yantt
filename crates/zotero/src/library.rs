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
    /// Zotero answers, but Better BibTeX is not installed or enabled.
    pub bbt_missing: bool,
}

#[derive(Default)]
struct State {
    cfg: Option<LibraryConfig>,
    entries: Vec<Entry>,
    source: Option<Source>,
    loaded: bool,
    /// Result of the last attempt to fetch from Zotero.
    online: Option<bool>,
    /// The last failure was a 404 of the Better BibTeX endpoint.
    bbt_missing: bool,
    refreshing: bool,
    /// The once-per-session full refresh was started.
    session_refresh_started: bool,
    /// No automatic full refresh before this time (after a bulk timeout).
    paused_until: Option<Instant>,
    /// No per-query request before this time (after one failed).
    live_backoff_until: Option<Instant>,
}

/// Pause of automatic full refreshes after a bulk timeout.
pub const BULK_PAUSE: Duration = Duration::from_secs(600);

/// Pause of per-query requests after one failed.
const LIVE_BACKOFF: Duration = Duration::from_secs(30);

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
            bbt_missing: s.online == Some(false) && s.bbt_missing,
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
    /// library offline and keeps what was there; a timeout also pauses automatic
    /// bulk refreshes for [`BULK_PAUSE`] (Zotero keeps building the huge answer
    /// after we gave up, so asking again soon makes it worse).
    ///
    /// Only call this for the once-per-session refresh or an explicit user request.
    ///
    /// # Errors
    /// See [`ZError`].
    pub fn refresh(&self) -> Result<usize, ZError> {
        self.ensure_loaded();
        let (client, cache_path) = {
            let s = lock(&self.state);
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
                s.bbt_missing = false;
                s.paused_until = None;
                Ok(n)
            }
            Err(e) => {
                s.online = Some(false);
                s.bbt_missing = e == ZError::Http(404);
                if e == ZError::Timeout {
                    s.paused_until = Some(Instant::now() + BULK_PAUSE);
                }
                if s.source == Some(Source::Zotero) {
                    s.source = Some(Source::Cache);
                }
                Err(e)
            }
        }
    }

    /// Whether automatic bulk refreshes are paused after a bulk timeout.
    #[must_use]
    pub fn bulk_paused(&self) -> bool {
        lock(&self.state)
            .paused_until
            .is_some_and(|t| Instant::now() < t)
    }

    /// The once-per-session full refresh, in the background: runs the first time it
    /// is called after the library was configured (or its settings changed), never
    /// again, and not at all while paused. `done` gets the outcome.
    /// Returns whether a refresh was started.
    pub fn refresh_once(self: &Arc<Self>, done: impl FnOnce(bool) + Send + 'static) -> bool {
        self.ensure_loaded();
        {
            let mut s = lock(&self.state);
            if s.refreshing
                || s.session_refresh_started
                || s.paused_until.is_some_and(|t| Instant::now() < t)
            {
                return false;
            }
            s.session_refresh_started = true;
            s.refreshing = true;
        }
        self.spawn_refresh(done);
        true
    }

    /// The user's explicit "Refresh Library": a full refresh in the background,
    /// even after a timeout pause. Ends that pause and the per-query back-off. Returns false if one is running.
    pub fn refresh_now(self: &Arc<Self>, done: impl FnOnce(bool) + Send + 'static) -> bool {
        self.ensure_loaded();
        {
            let mut s = lock(&self.state);
            // Even while a refresh runs, the next query asks Zotero again.
            s.paused_until = None;
            s.live_backoff_until = None;
            if s.refreshing {
                return false;
            }
            s.session_refresh_started = true;
            s.refreshing = true;
        }
        self.spawn_refresh(done);
        true
    }

    fn spawn_refresh(self: &Arc<Self>, done: impl FnOnce(bool) + Send + 'static) {
        let me = Arc::clone(self);
        std::thread::spawn(move || {
            let ok = me.refresh().is_ok();
            lock(&me.state).refreshing = false;
            done(ok);
        });
    }

    /// One per-query `item.search(query)` (short timeout), unless the last one
    /// failed less than [`LIVE_BACKOFF`] ago. Never asks for the whole library.
    fn live_search(&self, query: &str) -> Option<Vec<Entry>> {
        if query.trim().is_empty() {
            return None;
        }
        {
            let s = lock(&self.state);
            if s.live_backoff_until.is_some_and(|t| Instant::now() < t) {
                return None;
            }
        }
        let result = self.client().search(query);
        let mut s = lock(&self.state);
        match result {
            Ok(found) => {
                // Zotero is back after the full refresh failed (started late):
                // let the session refresh run once more.
                if s.online == Some(false) && s.source != Some(Source::Zotero) {
                    s.session_refresh_started = false;
                }
                s.live_backoff_until = None;
                s.bbt_missing = false;
                Some(found)
            }
            Err(e) => {
                s.live_backoff_until = Some(Instant::now() + LIVE_BACKOFF);
                s.online = Some(false);
                s.bbt_missing = e == ZError::Http(404);
                None
            }
        }
    }

    /// Search for `query`: asks Zotero for just that query (`item.search(query)`),
    /// merges the hits into memory and answers from what is known. An empty query
    /// or an unreachable Zotero answers from the cache alone.
    #[must_use]
    pub fn search(&self, query: &str, limit: usize) -> Answer {
        self.ensure_loaded();
        if let Some(found) = self.live_search(query) {
            let mut s = lock(&self.state);
            for e in found {
                match s.entries.iter_mut().find(|x| x.citekey == e.citekey) {
                    Some(x) => *x = e,
                    None => s.entries.push(e),
                }
            }
            s.online = Some(true);
            s.source.get_or_insert(Source::Zotero);
        }
        self.query(query, limit)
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
            self.live_search(citekey)?
                .into_iter()
                .find(|e| e.citekey == citekey)
        })
    }
}
