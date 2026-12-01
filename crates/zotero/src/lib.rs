//! Zotero access for YANTT: a client for the Better BibTeX JSON-RPC endpoint of the
//! running Zotero, a local cache of the last full result set, fuzzy search over it
//! and an offline fallback from a Better BibTeX auto-export file (CSL-JSON or BibTeX).
//!
//! No Zotero API key is needed: everything goes to `localhost` (D47).

mod cache;
mod client;
mod fuzzy;
mod library;
#[cfg(feature = "test-util")]
pub mod mock;
mod model;
mod parse;

pub use cache::default_path as default_cache_path;
pub use client::{
    BETTER_BIBLATEX_GUID, BETTER_BIBTEX_GUID, Client, DEFAULT_URL, Probe, missing_keys,
};
pub use fuzzy::fuzzy;
pub use library::{Answer, BULK_PAUSE, Library, LibraryConfig};
pub use model::{Attachment, Entry, Source, ZError};
pub use parse::{bib_blocks, bib_entries, csl_entries, export_entries, short_authors};
