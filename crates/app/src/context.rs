//! Round trip to the UI for `yantt context`: the socket thread emits a
//! `contextRequest` event and waits for the UI's `contextReply` command.

use crate::state::{EmitFn, lock};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;
use yantt_core_types::{CoreEvent, VaultPath};
use yantt_ops::OpsError;

/// How long an agent waits for the window.
pub const CONTEXT_TIMEOUT: Duration = Duration::from_secs(2);

/// What the UI reports.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextInfo {
    /// Active note.
    pub path: Option<VaultPath>,
    /// Selected text.
    pub selection: Option<String>,
    /// 1-based cursor line.
    pub cursor_line: Option<u32>,
    /// Latest events an agent should know about (a user save that displaced its text);
    /// filled in by the socket server, not by the window.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<crate::changelog::LogEntry>,
}

/// Pending requests.
#[derive(Default)]
pub struct ContextBridge {
    next: AtomicU64,
    pending: Mutex<HashMap<u64, Sender<ContextInfo>>>,
}

impl ContextBridge {
    /// Asks the UI and waits at most `timeout`. No window (nobody answers) is an error.
    pub fn request(&self, emit: &EmitFn, timeout: Duration) -> Result<ContextInfo, OpsError> {
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = channel();
        lock(&self.pending).insert(id, tx);
        emit(CoreEvent::ContextRequest { id });
        let r = rx.recv_timeout(timeout);
        lock(&self.pending).remove(&id);
        r.map_err(|_| OpsError::Io {
            msg: "context: no answer from the app window (is a window open?)".into(),
        })
    }

    /// Delivers the UI's answer; `false` if the request is gone (timed out).
    pub fn reply(&self, id: u64, info: ContextInfo) -> bool {
        lock(&self.pending)
            .remove(&id)
            .is_some_and(|tx| tx.send(info).is_ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn round_trip_and_timeout() {
        let bridge = Arc::new(ContextBridge::default());
        let b = Arc::clone(&bridge);
        let responder: EmitFn = Arc::new(move |ev| {
            if let CoreEvent::ContextRequest { id } = ev {
                let b = Arc::clone(&b);
                drop(std::thread::spawn(move || {
                    assert!(b.reply(
                        id,
                        ContextInfo {
                            path: VaultPath::from_rel("a.md").ok(),
                            selection: Some("sel".into()),
                            cursor_line: Some(3),
                            events: vec![],
                        },
                    ));
                }));
            }
        });
        let c = bridge.request(&responder, Duration::from_secs(2)).unwrap();
        assert_eq!(c.selection.as_deref(), Some("sel"));
        assert_eq!(c.cursor_line, Some(3));

        let nobody: EmitFn = Arc::new(|_| {});
        let e = bridge
            .request(&nobody, Duration::from_millis(50))
            .unwrap_err();
        assert!(matches!(e, OpsError::Io { .. }));
        // A late answer is dropped.
        assert!(!bridge.reply(99, c));
    }
}
