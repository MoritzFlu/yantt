//! Shared ids, paths, hashes and the UI protocol.

pub mod doc;
pub mod hash;
pub mod path;
pub mod protocol;

pub use doc::{DocId, DocMeta, Eol, detect};
pub use hash::ContentHash;
pub use path::{PathError, VaultPath};
pub use protocol::{
    BacklinkItem, Candidate, Cmd, CompleteKind, ConfigFileKind, ConfigPayload, CoreEvent, DirEntry,
    EditorSettings, FacetCount, KeyBind, MetaInput, NoteSummary, OutputMode, Recovery, Reply,
    SearchHit, ThemePayload, ThemeSummary, UiError, UiErrorKind, UserCommandInfo,
};
