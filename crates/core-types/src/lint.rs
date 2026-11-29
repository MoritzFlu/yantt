//! Lint diagnostics sent to the UI after a save.
//!
//! `from` and `to` are offsets into the saved text counted in UTF-16 code
//! units: the unit of CodeMirror positions (and of JavaScript strings).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// How serious a diagnostic is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum DiagSeverity {
    Error,
    Warning,
    Info,
    Hint,
}

/// One suggested replacement: replace `from..to` by `insert`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DiagFix {
    pub label: String,
    pub from: u32,
    pub to: u32,
    pub insert: String,
}

/// A finding of a lint source (regex rule, Vale, LanguageTool).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DiagItem {
    pub from: u32,
    pub to: u32,
    pub severity: DiagSeverity,
    /// Tool name (`[[lint.tool]] name`, or `rule` for regex rules).
    pub source: String,
    /// Rule or check id.
    pub rule: String,
    pub message: String,
    pub fixes: Vec<DiagFix>,
}
