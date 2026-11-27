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
    /// Save `text` for document `id`. `base` is the hash of the disk content the
    /// text derives from; `force` writes even if the disk differs or the file is gone.
    Save {
        id: DocId,
        #[ts(type = "number")]
        version: u64,
        base: ContentHash,
        force: bool,
        text: String,
    },
    /// Close a document.
    Close { id: DocId },
    /// Journal the unsaved `text` of document `id` (crash recovery). `base` is the
    /// hash of the disk content the text derives from.
    Journal {
        id: DocId,
        base: ContentHash,
        text: String,
    },
    /// Drop the recovery journal of `path` (the UI resolved or declined it).
    DiscardRecovery { path: VaultPath },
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

/// Unsaved text found in a swap journal when a note is opened.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Recovery {
    pub text: String,
    /// Disk hash the journaled text derived from.
    pub base: ContentHash,
    /// `base` equals the hash of the file now on disk.
    pub base_matches_disk: bool,
    /// Unix seconds when the text was journaled.
    #[ts(type = "number")]
    pub ts: u64,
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
#[serde(
    tag = "type",
    content = "data",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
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
        /// Journaled unsaved text of an earlier session that differs from the disk.
        recovery: Option<Recovery>,
        /// Text this note had when it was last closed or saved here, if the disk
        /// differs now (an external edit while the note was closed).
        seen_text: Option<String>,
    },
    Saved {
        id: DocId,
        #[ts(type = "number")]
        version: u64,
        hash: ContentHash,
    },
    /// The disk differs from `base`; nothing was written. `disk_text` is `None`
    /// if the disk content is not UTF-8.
    Conflict {
        id: DocId,
        disk: ContentHash,
        disk_text: Option<String>,
    },
    /// The file is gone; save again with `force` to recreate it.
    Missing {
        id: DocId,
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
    ThemeChanged {
        theme: ThemePayload,
    },
    Toast {
        message: String,
    },
    /// The file of an open document changed on disk. `text` is `None` if it is not UTF-8.
    DocChanged {
        id: DocId,
        hash: ContentHash,
        text: Option<String>,
    },
    /// The file of an open document is gone.
    DocMissing {
        id: DocId,
    },
    /// The file of an open document was renamed or moved.
    DocMoved {
        id: DocId,
        path: VaultPath,
    },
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
            base: ContentHash::of(b"b"),
            force: false,
            text: "x".into(),
        };
        let v = serde_json::to_value(&c).unwrap();
        assert_eq!(
            v,
            json!({"type":"save","data":{"id":1,"version":3,"base":ContentHash::of(b"b"),"force":false,"text":"x"}})
        );
        let back: Cmd = serde_json::from_value(v).unwrap();
        assert!(matches!(
            back,
            Cmd::Save {
                force: false,
                version: 3,
                ..
            }
        ));
    }

    #[test]
    fn reply_conflict_and_missing_shape() {
        let h = ContentHash::of(b"d");
        let r = Reply::Conflict {
            id: DocId(2),
            disk: h,
            disk_text: None,
        };
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["type"], "conflict");
        assert_eq!(v["data"]["diskText"], serde_json::Value::Null);
        assert!(matches!(
            serde_json::from_value::<Reply>(v).unwrap(),
            Reply::Conflict {
                disk_text: None,
                ..
            }
        ));
        let m = serde_json::to_value(Reply::Missing { id: DocId(2) }).unwrap();
        assert_eq!(m, json!({"type":"missing","data":{"id":2}}));
    }

    #[test]
    fn doc_events_round_trip() {
        let h = ContentHash::of(b"d");
        let e = CoreEvent::DocChanged {
            id: DocId(1),
            hash: h,
            text: Some("t".into()),
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["type"], "docChanged");
        assert_eq!(v["data"]["text"], "t");
        assert!(matches!(
            serde_json::from_value::<CoreEvent>(v).unwrap(),
            CoreEvent::DocChanged { text: Some(_), .. }
        ));
        let e = CoreEvent::DocMissing { id: DocId(1) };
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            json!({"type":"docMissing","data":{"id":1}})
        );
        let e = CoreEvent::DocMoved {
            id: DocId(1),
            path: VaultPath::from_rel("a/b.md").unwrap(),
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["type"], "docMoved");
        assert!(matches!(
            serde_json::from_value::<CoreEvent>(v).unwrap(),
            CoreEvent::DocMoved { .. }
        ));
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
            recovery: None,
            seen_text: None,
        };
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["type"], "opened");
        assert_eq!(v["data"]["meta"]["finalNewline"], true);
        assert_eq!(v["data"]["recovery"], serde_json::Value::Null);
        assert_eq!(v["data"]["seenText"], serde_json::Value::Null);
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
    fn journal_cmds_and_recovery_shape() {
        let h = ContentHash::of(b"b");
        let c = Cmd::Journal {
            id: DocId(4),
            base: h,
            text: "t".into(),
        };
        assert_eq!(
            serde_json::to_value(&c).unwrap(),
            json!({"type":"journal","data":{"id":4,"base":h,"text":"t"}})
        );
        let c: Cmd =
            serde_json::from_value(json!({"type":"discardRecovery","data":{"path":"a/b.md"}}))
                .unwrap();
        assert!(matches!(c, Cmd::DiscardRecovery { .. }));
        let r = Reply::Opened {
            id: DocId(1),
            path: VaultPath::from_rel("a.md").unwrap(),
            text: String::new(),
            meta: detect(b""),
            hash: h,
            recovery: Some(Recovery {
                text: "r".into(),
                base: h,
                base_matches_disk: true,
                ts: 9,
            }),
            seen_text: Some("s".into()),
        };
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["data"]["seenText"], "s");
        assert_eq!(v["data"]["recovery"]["baseMatchesDisk"], true);
        assert_eq!(v["data"]["recovery"]["ts"], 9);
        assert_eq!(v["data"]["recovery"]["text"], "r");
        assert!(matches!(
            serde_json::from_value::<Reply>(v).unwrap(),
            Reply::Opened {
                recovery: Some(_),
                seen_text: Some(_),
                ..
            }
        ));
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
