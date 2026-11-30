//! Types of background jobs (runner), plots and exports as the UI sees them.

use crate::VaultPath;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Where a job is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum JobState {
    Queued,
    Running,
    Done,
    Failed,
    Cancelled,
}

/// A background job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct JobInfo {
    pub id: u32,
    /// `command`, `plot`, `export`, `lint`.
    pub kind: String,
    pub title: String,
    pub state: JobState,
    /// Why it failed or was cancelled.
    pub detail: Option<String>,
}

/// Whether a plot block is up to date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum PlotState {
    Fresh,
    /// Script, interpreter, arguments or declared inputs changed since the last run.
    Stale,
    NeverRun,
    /// The marker cannot be used (see `message`).
    Invalid,
}

/// One plot marker of a note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PlotBlockInfo {
    /// 0-based position among the plot markers of the note.
    pub index: u32,
    /// 1-based line of the marker comment.
    pub line: u32,
    pub script: String,
    pub out: String,
    pub state: PlotState,
    pub message: Option<String>,
}

/// A file covered by a plot trust decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PlotFile {
    pub path: String,
    /// First 12 hex digits of the content hash.
    pub hash: String,
}

/// What the user must confirm before a plot script runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PlotConfirm {
    pub script: String,
    pub script_text: String,
    /// Every file whose hash is part of the decision (the script and all `*.py`
    /// files under its folder).
    pub files: Vec<PlotFile>,
    /// Hash to send back as `confirm` to accept.
    pub hash: String,
    pub python: String,
    /// What the decision does not cover.
    pub not_covered: String,
}

/// Output format of a Pandoc export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ExportFormat {
    Tex,
    Pdf,
    Docx,
}

/// Where exports can go.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ExportTargets {
    /// Overleaf repositories of the vault (vault-relative paths).
    pub overleaf: Vec<String>,
    /// Configured subfolder inside an Overleaf repository.
    pub subfolder: String,
    /// The configured pandoc program when it cannot be found (an export would fail).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pandoc_missing: Option<String>,
}

/// Result of a `.bib` export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BibExported {
    pub path: VaultPath,
    pub written: u32,
    /// Cited keys that the bibliography does not know.
    pub missing: Vec<String>,
}
