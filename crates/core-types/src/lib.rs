//! Shared ids, paths, hashes and the UI protocol.

pub mod doc;
pub mod hash;
pub mod path;

pub use doc::{DocId, DocMeta, Eol, detect};
pub use hash::ContentHash;
pub use path::{PathError, VaultPath};
