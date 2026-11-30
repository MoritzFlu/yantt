//! Plain data of the Zotero integration.

use serde::{Deserialize, Serialize};

/// One bibliography entry as the UI needs it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Entry {
    /// Citation key (Better BibTeX key).
    pub citekey: String,
    pub title: String,
    /// Full author names, "Given Family".
    #[serde(default)]
    pub authors: Vec<String>,
    /// "Smith", "Smith & Jones" or "Smith et al.".
    #[serde(default)]
    pub short_authors: String,
    #[serde(default)]
    pub year: Option<String>,
    /// Zotero item key, when the source tells it.
    #[serde(default)]
    pub key: Option<String>,
    /// Whether a PDF attachment is known to exist; `None` when the source does not say.
    #[serde(default)]
    pub has_pdf: Option<bool>,
}

/// A file attachment of an item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    /// Zotero attachment key (8 characters).
    pub key: String,
    /// Absolute path of the file, if it is stored locally.
    pub path: Option<String>,
    /// The `zotero://open-pdf/...` URI as Better BibTeX reports it.
    pub open: Option<String>,
}

impl Attachment {
    /// Whether this looks like a PDF (a missing path counts: the file may be synced lazily).
    #[must_use]
    pub fn is_pdf(&self) -> bool {
        self.path
            .as_deref()
            .is_none_or(|p| p.to_ascii_lowercase().ends_with(".pdf"))
    }

    /// The URI that opens the attachment in Zotero's PDF reader (`page` is 1-based).
    /// `None` if the key is not a plain alphanumeric key.
    #[must_use]
    pub fn open_uri(&self, page: Option<u32>) -> Option<String> {
        if self.key.is_empty() || !self.key.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return None;
        }
        let base = self
            .open
            .as_deref()
            .filter(|o| valid_open_uri(o, &self.key))
            .map_or_else(
                || format!("zotero://open-pdf/library/items/{}", self.key),
                str::to_owned,
            );
        Some(match page {
            Some(p) if p > 0 => format!("{base}?page={p}"),
            _ => base,
        })
    }
}

/// `zotero://open-pdf/(library|groups/<id>)/items/<key>` with nothing else.
fn valid_open_uri(uri: &str, key: &str) -> bool {
    let Some(rest) = uri.strip_prefix("zotero://open-pdf/") else {
        return false;
    };
    let Some(prefix) = rest.strip_suffix(&format!("/items/{key}")) else {
        return false;
    };
    prefix == "library"
        || prefix
            .strip_prefix("groups/")
            .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
}

/// Where a result set came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// Fetched from the running Zotero in this session.
    Zotero,
    /// The configured auto-export file.
    Export,
    /// The local cache of an earlier Zotero result.
    Cache,
}

/// Why a Zotero request failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZError {
    /// Nothing answered (connection refused, DNS, ...).
    Unreachable(String),
    /// The request exceeded its time limit.
    Timeout,
    /// A non-2xx HTTP status (404: Better BibTeX is not installed).
    Http(u16),
    /// The answer was not what the protocol says.
    Protocol(String),
    /// A JSON-RPC error object.
    Rpc { code: i64, message: String },
    /// A local file could not be read.
    Io(String),
}

impl std::fmt::Display for ZError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // The system error (connection refused, os error 111, ...) is of no use to the user.
            Self::Unreachable(_) => f.write_str("Zotero is not reachable (is it running?)"),
            Self::Timeout => f.write_str("Zotero did not answer in time"),
            Self::Http(404) => f.write_str("Zotero answered 404 (is Better BibTeX installed?)"),
            Self::Http(c) => write!(f, "Zotero answered HTTP {c}"),
            Self::Protocol(m) => write!(f, "unexpected answer from Zotero: {m}"),
            Self::Rpc { code, message } => write!(f, "Better BibTeX error {code}: {message}"),
            Self::Io(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for ZError {}
