//! The settings schema and the messages of the Settings view. The schema itself
//! lives in `yantt-config`; these are the types the UI receives.

use crate::{ContentHash, KeyBind, OutputMode, TodoStatus};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

/// A file the Settings view edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SettingsFile {
    /// `config.toml` in the config directory.
    Config,
    /// `keymap.toml` in the config directory.
    Keymap,
    /// `.notes.toml` in the vault root.
    Notes,
    /// `user.css` in the config directory (text editing only).
    UserCss,
}

/// What a setting holds and how it is validated and edited.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "camelCase")]
#[ts(export)]
pub enum SettingKind {
    /// An integer in `min..=max`.
    #[serde(rename_all = "camelCase")]
    Int {
        #[ts(type = "number")]
        min: i64,
        #[ts(type = "number")]
        max: i64,
    },
    /// `true` or `false`.
    Bool,
    /// Free text.
    Text,
    /// A file or folder path (may be empty to unset).
    Path,
    /// An `http(s)` URL.
    Url,
    /// The id of a theme.
    Theme,
    /// One of `options`.
    #[serde(rename_all = "camelCase")]
    Enum { options: Vec<String> },
}

/// One setting: the single source of truth for the UI, the validation and the
/// documentation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SettingDef {
    /// Dotted key path in the file, e.g. `editor.font_size`.
    pub key: String,
    /// The file it lives in.
    pub file: SettingsFile,
    /// Section of the Settings view.
    pub section: String,
    /// Short label.
    pub label: String,
    /// One-line help.
    pub description: String,
    pub kind: SettingKind,
    /// Value used when the key is not in the file (`null`: none).
    #[ts(type = "unknown")]
    pub default: Value,
    /// A change takes effect only after a restart.
    pub restart: bool,
}

/// The value of one setting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SettingValue {
    pub key: String,
    /// What the file says (`null`: not set).
    #[ts(type = "unknown")]
    pub value: Value,
    /// What is in effect (the value, else the default).
    #[ts(type = "unknown")]
    pub effective: Value,
}

/// State of an editable file; `hash` is the compare-and-swap token for writes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SettingsFileState {
    pub file: SettingsFile,
    /// Absolute path (empty for `notes` without a vault).
    pub path: String,
    pub exists: bool,
    /// Hash of the bytes now on disk (of nothing when the file is missing).
    pub hash: ContentHash,
    /// Why the file cannot be edited here (syntax error, no vault).
    pub problem: Option<String>,
}

/// A `[[commands]]` entry as shown in Settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct UserCommandRow {
    pub name: String,
    pub run: String,
    pub key: Option<String>,
    pub output: OutputMode,
}

/// A `[[lint.rule]]` or `[[lint.tool]]` entry as shown in Settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct LintRow {
    /// `rule` or `tool`.
    pub kind: String,
    pub name: String,
    /// Pattern of a rule, command or URL of a tool.
    pub detail: String,
    pub severity: Option<String>,
}

/// Everything the Settings view shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SettingsSnapshot {
    pub schema: Vec<SettingDef>,
    pub values: Vec<SettingValue>,
    pub files: Vec<SettingsFileState>,
    /// Effective task statuses (`.notes.toml`).
    pub statuses: Vec<TodoStatus>,
    /// `[[todo.status]]` is present in `.notes.toml`.
    pub statuses_explicit: bool,
    /// `[[bind]]` entries of `keymap.toml`.
    pub binds: Vec<KeyBind>,
    pub commands: Vec<UserCommandRow>,
    pub lint: Vec<LintRow>,
    /// Theme chosen with the quick toggle for this session (state file), if any.
    pub theme_override: Option<String>,
    /// Open vault, if any (`.notes.toml` settings need one).
    pub vault: Option<String>,
    pub warnings: Vec<String>,
}

/// An error attached to one field (`key`; empty for the whole file).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FieldError {
    pub key: String,
    pub message: String,
}

/// One change to a settings file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "camelCase")]
#[ts(export)]
pub enum SettingEdit {
    /// Sets the key.
    #[serde(rename_all = "camelCase")]
    Set {
        key: String,
        #[ts(type = "unknown")]
        value: Value,
    },
    /// Removes the key (back to its default; a commented default line comes back).
    #[serde(rename_all = "camelCase")]
    Reset { key: String },
    /// Replaces all `[[bind]]` entries.
    #[serde(rename_all = "camelCase")]
    SetBinds { binds: Vec<KeyBind> },
    /// Replaces all `[[todo.status]]` entries (an empty list restores the defaults).
    #[serde(rename_all = "camelCase")]
    SetStatuses { statuses: Vec<TodoStatus> },
}

/// Result of a settings write. Nothing was written unless `ok`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SettingsWritten {
    pub ok: bool,
    /// The new file hash after a write.
    pub hash: Option<ContentHash>,
    /// The file changed since `expect`: reload.
    pub stale: bool,
    pub errors: Vec<FieldError>,
}

/// Result of "Test connection".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ConnectionTest {
    pub ok: bool,
    pub message: String,
}
