//! Shared ids, paths, hashes and the UI protocol.

pub mod doc;
pub mod hash;
pub mod path;
pub mod protocol;

pub use doc::{DocId, DocMeta, Eol, detect};
pub use hash::ContentHash;
pub use path::{PathError, VaultPath};
pub use protocol::{
    Cmd, ConfigFileKind, ConfigPayload, CoreEvent, DirEntry, EditorSettings, KeyBind, OutputMode,
    Recovery, Reply, ThemePayload, ThemeSummary, UiError, UiErrorKind, UserCommandInfo,
};
