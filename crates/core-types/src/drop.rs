//! Files dropped on the editor.

use crate::VaultPath;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// What became of one dropped file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum DropKind {
    /// An image now at `path` (copied into `assets/`, or already in the vault).
    Image,
    /// Not an image: only a link to `path` (in the vault) or to `abs` (outside); nothing was copied.
    Link,
    /// An image larger than the limit: ask the user, then drop it again with `allowLarge`.
    Confirm,
    /// Could not be used; see `error`.
    Failed,
}

/// Result for one dropped file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DropItem {
    pub kind: DropKind,
    /// File name as dropped.
    pub name: String,
    /// Absolute path as dropped.
    pub abs: String,
    /// Vault path of the stored or in-vault file.
    pub path: Option<VaultPath>,
    #[ts(type = "number")]
    pub size: u64,
    pub error: Option<String>,
}
