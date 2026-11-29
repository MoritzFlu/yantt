//! Disposable in-memory index over the notes folder.

pub mod build;
pub mod extract;
pub mod frontmatter;
pub mod note;
pub mod query;
pub mod store;
pub mod todo;

pub use build::{Index, IndexEvent, RescanToken, ScanResult, indexable};
pub use query::{Hit, Query, QueryError, SearchResult, search, search_with};
pub use store::{Backlink, FacetKey, IndexSnap, NoteEntry, NoteId, Resolution, link_norm, norm};
