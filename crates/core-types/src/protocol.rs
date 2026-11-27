//! Protocol between the UI and the core. TypeScript bindings are generated into
//! `ui/src/gen/` by `cargo test -p yantt-core-types` (see `.cargo/config.toml`).
//!
//! `u64` fields are exported as TS `number`: versions stay far below 2^53.

use crate::{ContentHash, DocId, DocMeta, VaultPath};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Commands from the UI to the core. Serialised as `{"type": "...", "data": {...}}`.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(
    tag = "type",
    content = "data",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum Cmd {
    /// App state needed at startup: vault (if configured) and theme.
    GetStartup,
    /// Use `path` (absolute) as the notes folder; runs first-run setup.
    OpenVault { path: String },
    /// List a directory; `None` is the vault root.
    ListDir { dir: Option<VaultPath> },
    /// Open a note.
    Open { path: VaultPath },
    /// Save `text` for document `id`.
    Save {
        id: DocId,
        #[ts(type = "number")]
        version: u64,
        text: String,
    },
    /// Close a document.
    Close { id: DocId },
    /// Switch to a builtin theme.
    SetTheme { id: String },
    /// Spike: clipboard image to `assets/`.
    PasteImage { note: VaultPath },
    /// Record a UI timing metric.
    ReportMetric { name: String, value_ms: f64 },
    /// Return recorded metrics.
    GetMetrics,
}

/// One directory entry.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DirEntry {
    pub path: VaultPath,
    pub name: String,
    pub is_dir: bool,
}

/// A theme as sent to the UI.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ThemePayload {
    pub id: String,
    /// `"light"` or `"dark"`.
    pub appearance: String,
    pub css_vars: Vec<(String, String)>,
    /// Terminal colours, filled by the app from the theme crate.
    #[ts(type = "Record<string, string>")]
    pub xterm: serde_json::Value,
}

/// Replies to a [`Cmd`].
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
#[ts(export)]
pub enum Reply {
    Startup {
        vault: Option<String>,
        theme: ThemePayload,
    },
    VaultOpened {
        root: String,
        created: Vec<String>,
    },
    Dir {
        entries: Vec<DirEntry>,
    },
    Opened {
        id: DocId,
        path: VaultPath,
        text: String,
        meta: DocMeta,
        hash: ContentHash,
    },
    Saved {
        id: DocId,
        #[ts(type = "number")]
        version: u64,
        hash: ContentHash,
    },
    Conflict {
        id: DocId,
        disk: ContentHash,
    },
    Theme {
        theme: ThemePayload,
    },
    ImageSaved {
        path: VaultPath,
    },
    Metrics {
        entries: Vec<(String, f64)>,
    },
    Ok,
}

/// Events pushed from the core to the UI.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
#[ts(export)]
pub enum CoreEvent {
    ThemeChanged { theme: ThemePayload },
    Toast { message: String },
}

/// Error reported to the UI.
#[derive(Debug, Clone, Serialize, Deserialize, TS, thiserror::Error)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
#[error("{kind:?}: {message}")]
pub struct UiError {
    pub kind: UiErrorKind,
    pub message: String,
}

/// Category of a [`UiError`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum UiErrorKind {
    NotFound,
    NotUtf8,
    InvalidPath,
    Io,
    StaleVersion,
    NoVault,
    Clipboard,
    Internal,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Eol, detect};
    use serde_json::json;

    #[test]
    fn cmd_save_shape() {
        let c = Cmd::Save {
            id: DocId(1),
            version: 3,
            text: "x".into(),
        };
        assert_eq!(
            serde_json::to_value(&c).unwrap(),
            json!({"type":"save","data":{"id":1,"version":3,"text":"x"}})
        );
    }

    #[test]
    fn cmd_unit_shape() {
        assert_eq!(
            serde_json::to_value(Cmd::GetStartup).unwrap(),
            json!({"type":"getStartup"})
        );
        let c: Cmd = serde_json::from_value(json!({"type":"getStartup"})).unwrap();
        assert!(matches!(c, Cmd::GetStartup));
    }

    #[test]
    fn reply_opened_round_trip() {
        let r = Reply::Opened {
            id: DocId(7),
            path: VaultPath::from_rel("a/b.md").unwrap(),
            text: "hi".into(),
            meta: detect(b"hi\n"),
            hash: ContentHash::of(b"hi\n"),
        };
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["type"], "opened");
        assert_eq!(v["data"]["meta"]["finalNewline"], true);
        let back: Reply = serde_json::from_value(v).unwrap();
        match back {
            Reply::Opened { id, meta, .. } => {
                assert_eq!(id, DocId(7));
                assert_eq!(meta.eol, Eol::Lf);
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn ui_error_json() {
        let e = UiError {
            kind: UiErrorKind::NotUtf8,
            message: "bad".into(),
        };
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            json!({"kind":"notUtf8","message":"bad"})
        );
        assert_eq!(e.to_string(), "NotUtf8: bad");
    }
}
