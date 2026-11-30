//! Recent change events of the vault for agents (`yantt log`, `yantt context`).
//!
//! The socket gives a client no events, so what happened to its work is kept here: writes
//! made through the socket, and the one event an agent must not miss, a user save that
//! displaced its text (Keep mine) and left it as a conflict copy. In memory, newest last,
//! at most [`MAX`] entries.

use crate::state::{AppState, lock};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::Mutex;

/// Entries kept.
pub const MAX: usize = 200;
/// Entries of `yantt context`.
pub const CONTEXT_EVENTS: usize = 5;

/// One event.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogEntry {
    /// Unix milliseconds.
    pub at: u64,
    /// Who caused it: a client name, `user` or `external`.
    pub origin: String,
    /// Note path (vault-relative).
    pub path: String,
    /// `wrote`, `moved`, `removed` or `overwritten`.
    pub kind: String,
    /// The client whose text the event concerns (`overwritten`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub affected: Option<String>,
    /// Human-readable detail.
    pub detail: String,
}

/// The ring buffer.
#[derive(Default)]
pub struct ChangeLog(Mutex<VecDeque<LogEntry>>);

impl ChangeLog {
    /// Adds an entry (the oldest goes when the log is full).
    pub fn push(&self, e: LogEntry) {
        let mut g = lock(&self.0);
        if g.len() >= MAX {
            g.pop_front();
        }
        g.push_back(e);
    }

    /// Entries at or after `since` (unix ms), oldest first.
    pub fn since(&self, since: u64) -> Vec<LogEntry> {
        lock(&self.0)
            .iter()
            .filter(|e| e.at >= since)
            .cloned()
            .collect()
    }

    /// The latest `n` `overwritten` entries, oldest first.
    pub fn latest_overwritten(&self, n: usize) -> Vec<LogEntry> {
        let g = lock(&self.0);
        let mut v: Vec<LogEntry> = g
            .iter()
            .rev()
            .filter(|e| e.kind == "overwritten")
            .take(n)
            .cloned()
            .collect();
        v.reverse();
        v
    }
}

/// A write made through the socket by `client` (`op` is the wire operation).
pub(crate) fn record_write(
    app: &AppState,
    client: Option<&str>,
    op: &str,
    kind: &str,
    path: &str,
    detail: String,
) {
    let detail = if op.is_empty() {
        detail
    } else if detail.is_empty() {
        format!("via {op}")
    } else {
        format!("{detail} (via {op})")
    };
    app.changes.push(LogEntry {
        at: crate::origin::now_ms(),
        origin: client.unwrap_or("a client").to_owned(),
        path: path.to_owned(),
        kind: kind.to_owned(),
        affected: None,
        detail,
    });
}

/// A user save displaced text that was kept as `copy`.
pub(crate) fn record_overwritten(app: &AppState, job: &crate::displaced::Job, copy: &Path) {
    let who = if job.forced {
        "user kept their version"
    } else {
        "user saved over your newer write"
    };
    app.changes.push(LogEntry {
        at: crate::origin::now_ms(),
        origin: "user".into(),
        path: job.label.clone(),
        kind: "overwritten".into(),
        affected: job.affected.clone(),
        detail: format!("{who}; your text saved as conflict copy {}", copy.display()),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(at: u64, kind: &str) -> LogEntry {
        LogEntry {
            at,
            origin: "claude-code".into(),
            path: "a.md".into(),
            kind: kind.into(),
            affected: None,
            detail: String::new(),
        }
    }

    #[test]
    fn since_filters_and_ring_is_bounded() {
        let l = ChangeLog::default();
        for i in 0..(MAX as u64 + 5) {
            l.push(e(i, if i % 2 == 0 { "wrote" } else { "overwritten" }));
        }
        assert_eq!(l.since(0).len(), MAX);
        assert_eq!(l.since(0)[0].at, 5);
        assert_eq!(l.since(MAX as u64).len(), 5);
        let o = l.latest_overwritten(3);
        assert_eq!(o.len(), 3);
        assert!(o[0].at < o[2].at);
        assert!(o.iter().all(|x| x.kind == "overwritten"));
    }
}
