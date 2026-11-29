//! Shared ids, paths, hashes and the UI protocol.

pub mod doc;
pub mod hash;
pub mod path;
pub mod protocol;

pub use doc::{DocId, DocMeta, Eol, detect};
pub use hash::ContentHash;
pub use path::{PathError, VaultPath};
pub use protocol::{
    BacklinkItem, Candidate, ChangeOrigin, ChangedNote, Cmd, CompleteKind, ConfigFileKind,
    ConfigPayload, CoreEvent, DirEntry, EditorSettings, FacetCount, GitFile, GitFlag, GitKind,
    GitMode, GitRepoState, KeyBind, MetaInput, NoteSummary, OriginKind, OutputMode, Recovery,
    ReplayOutcome, Reply, SearchHit, Secret, ThemePayload, ThemeSummary, UiError, UiErrorKind,
    UserCommandInfo,
};
