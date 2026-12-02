//! Shared ids, paths, hashes and the UI protocol.

pub mod date;
pub mod doc;
pub mod drop;
pub mod hash;
pub mod jobs;
pub mod lint;
pub mod path;
pub mod protocol;
pub mod settings;
pub mod todo;

pub use date::{CivilDate, parse_when};
pub use doc::{DocId, DocMeta, Eol, detect};
pub use drop::{DropItem, DropKind};
pub use hash::ContentHash;
pub use jobs::{
    BibExported, ExportFormat, ExportTargets, JobInfo, JobState, PlotBlockInfo, PlotConfirm,
    PlotFile, PlotState,
};
pub use lint::{DiagFix, DiagItem, DiagSeverity};
pub use path::{PathError, VaultPath};
pub use protocol::{
    BacklinkItem, Candidate, ChangeOrigin, ChangedNote, Cmd, CompleteKind, ConfigFileKind,
    ConfigPayload, CoreEvent, DirEntry, EditorSettings, FacetCount, GitFile, GitFlag, GitKind,
    GitMetadata, GitMode, GitRepoState, HeadingItem, KeyBind, MetaInput, NoteSummary, OriginKind,
    OutputMode, Recovery, ReplayOutcome, Reply, SearchHit, Secret, StripFile, StripKinds,
    StripLine, StripTarget, ThemePayload, ThemeSummary, TrashItem, UiError, UiErrorKind,
    UserCommandInfo,
};
pub use settings::{
    ConnectionTest, FieldError, LintRow, SettingDef, SettingEdit, SettingKind, SettingValue,
    SettingsFile, SettingsFileState, SettingsSnapshot, SettingsWritten, UserCommandRow,
};
pub use todo::{
    TASK_COLORS, TodoCategory, TodoGroup, TodoItem, TodoQuery, TodoRef, TodoRemoved, TodoSettings,
    TodoStatus, TodoWrite, is_slug, normalize_color, slugify,
};
