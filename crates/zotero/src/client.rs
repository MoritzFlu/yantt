//! HTTP client for Zotero's local server (blocking, short timeouts).

use crate::model::{Attachment, Entry, ZError};
use crate::parse;
use serde_json::{Value, json};
use std::time::Duration;

/// Where Zotero's local server listens by default.
pub const DEFAULT_URL: &str = "http://localhost:23119";
const RPC_PATH: &str = "/better-bibtex/json-rpc";
const PING_PATH: &str = "/connector/ping";
/// Answers larger than this are refused.
const MAX_BODY: u64 = 256 * 1024 * 1024;

/// GUID of the "Better BibLaTeX" translator (`translators/Better BibLaTeX.json` of
/// retorquere/zotero-better-bibtex, `translatorID`).
pub const BETTER_BIBLATEX_GUID: &str = "f895aa0d-f28e-47fe-b247-2ea77c6ed583";
/// GUID of the "Better BibTeX" translator (same place, `Better BibTeX.json`).
pub const BETTER_BIBTEX_GUID: &str = "ca65189f-8815-4afe-8c8b-8c7c15f0edca";

/// What a running Zotero offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Probe {
    /// Nothing answers at the URL.
    Down,
    /// Zotero answers, Better BibTeX does not.
    BbtMissing,
    /// Zotero and Better BibTeX answer.
    Ready,
}

/// A client for one Zotero server.
#[derive(Debug, Clone)]
pub struct Client {
    base: String,
    timeout: Duration,
    bulk_timeout: Duration,
}

fn map_err(e: ureq::Error) -> ZError {
    match e {
        ureq::Error::Timeout(_) => ZError::Timeout,
        ureq::Error::StatusCode(c) => ZError::Http(c),
        ureq::Error::Io(io) if io.kind() == std::io::ErrorKind::TimedOut => ZError::Timeout,
        other => ZError::Unreachable(other.to_string()),
    }
}

impl Client {
    /// A client for `base` (e.g. `http://localhost:23119`) with 1 s timeouts; the
    /// full-library fetch may take 10 s.
    #[must_use]
    pub fn new(base: &str) -> Self {
        Self::with_timeouts(base, Duration::from_secs(1), Duration::from_secs(10))
    }

    /// As [`Client::new`] with explicit timeouts (`timeout` for ping, attachments and
    /// single lookups, `bulk_timeout` for the full result set).
    #[must_use]
    pub fn with_timeouts(base: &str, timeout: Duration, bulk_timeout: Duration) -> Self {
        Self {
            base: base.trim().trim_end_matches('/').to_owned(),
            timeout,
            bulk_timeout,
        }
    }

    fn agent(&self, total: Duration) -> ureq::Agent {
        ureq::Agent::config_builder()
            .timeout_connect(Some(self.timeout.min(total)))
            .timeout_global(Some(total))
            .http_status_as_error(true)
            .build()
            .into()
    }

    fn read(resp: &mut ureq::http::Response<ureq::Body>) -> Result<String, ZError> {
        resp.body_mut()
            .with_config()
            .limit(MAX_BODY)
            .read_to_string()
            .map_err(map_err)
    }

    /// Whether Zotero's connector server answers (`GET /connector/ping`).
    #[must_use]
    pub fn ping(&self) -> bool {
        self.agent(self.timeout)
            .get(&format!("{}{PING_PATH}", self.base))
            .call()
            .is_ok()
    }

    /// Whether Better BibTeX answers its JSON-RPC endpoint. A 404 ("No endpoint
    /// found") from a running Zotero means the plugin is missing or disabled.
    #[must_use]
    pub fn probe(&self) -> Probe {
        if !self.ping() {
            return Probe::Down;
        }
        match self.rpc("api.ready", &json!([]), self.timeout) {
            Err(ZError::Http(404)) => Probe::BbtMissing,
            Err(ZError::Unreachable(_) | ZError::Timeout) => Probe::Down,
            _ => Probe::Ready,
        }
    }

    fn rpc(&self, method: &str, params: &Value, total: Duration) -> Result<Value, ZError> {
        let body = json!({"jsonrpc": "2.0", "method": method, "params": params}).to_string();
        let mut resp = self
            .agent(total)
            .post(&format!("{}{RPC_PATH}", self.base))
            .header("Accept", "application/json")
            .content_type("application/json")
            .send(body)
            .map_err(map_err)?;
        parse::rpc_result(&Self::read(&mut resp)?)
    }

    /// `item.search(terms)`: quick search; an empty string returns every item.
    /// Items without a citation key are dropped.
    ///
    /// # Errors
    /// See [`ZError`].
    pub fn search(&self, terms: &str) -> Result<Vec<Entry>, ZError> {
        let total = if terms.trim().is_empty() {
            self.bulk_timeout
        } else {
            self.timeout
        };
        let v = self.rpc("item.search", &json!([terms]), total)?;
        if !v.is_array() {
            return Err(ZError::Protocol("item.search result is not a list".into()));
        }
        Ok(parse::csl_entries(&v))
    }

    /// `item.attachments(citekey)`: all attachments of the item.
    ///
    /// # Errors
    /// See [`ZError`]; an unknown key is an RPC error (-32602).
    pub fn attachments(&self, citekey: &str) -> Result<Vec<Attachment>, ZError> {
        let v = self.rpc("item.attachments", &json!([citekey]), self.timeout)?;
        Ok(parse::attachments(&v))
    }

    /// `item.export(citekeys, translator)`: the bibliography text of exactly these
    /// items. `translator` is a name or GUID of a Better BibTeX translator (pass a
    /// GUID: it does not depend on the label). Better BibTeX refuses the whole
    /// request if a key is unknown (`not found: a, b`, code -32602) or ambiguous; see
    /// [`missing_keys`] to read the unknown keys from that error.
    ///
    /// # Errors
    /// See [`ZError`].
    pub fn export(&self, citekeys: &[String], translator: &str) -> Result<String, ZError> {
        let v = self.rpc(
            "item.export",
            &json!([citekeys, translator]),
            self.bulk_timeout,
        )?;
        v.as_str()
            .map(str::to_owned)
            .ok_or_else(|| ZError::Protocol("item.export result is not text".into()))
    }
}

/// The unknown keys named by an `item.export` error (`not found: a, b`), if any.
#[must_use]
pub fn missing_keys(e: &ZError) -> Vec<String> {
    let ZError::Rpc { message, .. } = e else {
        return Vec::new();
    };
    message
        .lines()
        .find_map(|l| l.strip_prefix("not found:"))
        .map(|l| {
            l.split(',')
                .map(|k| k.trim().to_owned())
                .filter(|k| !k.is_empty())
                .collect()
        })
        .unwrap_or_default()
}
