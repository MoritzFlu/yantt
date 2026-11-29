//! Provenance of file changes (D38).
//!
//! A write through the socket is announced to the watcher's handler directly
//! (`socket::after_write`). Just before that, the origin of the write (client name
//! and operation) is recorded here per path; the handler takes it when it emits
//! `DocChanged` for that path. Anything else the watcher sees is `External`: an
//! unknown writer is never given a name. Entries expire after [`EXPIRY`].
//!
//! The origin is also stored in the seen snapshot of the note (if one exists), so a
//! change made while the note is closed is explained when it is opened again.

use crate::socket::Caller;
use crate::state::{AppState, lock};
use crate::watch::WatchEvent;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use yantt_core_types::{ChangeOrigin, ContentHash, OriginKind, VaultPath};

/// How long a recorded origin waits for its `DocChanged`.
pub(crate) const EXPIRY: Duration = Duration::from_secs(5);

/// Unix milliseconds now.
pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Vault paths of the notes whose content `events` (from `after_write`) report.
pub(crate) fn written_paths(root: &Path, events: &[WatchEvent]) -> Vec<VaultPath> {
    events
        .iter()
        .filter_map(|e| match e {
            WatchEvent::Changed(p) => VaultPath::from_abs(root, p).ok(),
            _ => None,
        })
        .collect()
}

/// Records that `caller` wrote `paths` (before the handler looks at them).
pub(crate) fn record(app: &AppState, root: &Path, paths: &[VaultPath], caller: &Caller) {
    let origin = ChangeOrigin {
        kind: OriginKind::Socket,
        op: Some(caller.op.clone()).filter(|o| !o.is_empty()),
        client: caller.client.clone(),
        at: now_ms(),
    };
    {
        let mut map = lock(&app.origins);
        map.retain(|_, (_, t)| t.elapsed() < EXPIRY);
        for p in paths {
            map.insert(p.clone(), (origin.clone(), Instant::now()));
        }
    }
    let seen = crate::journal::seen_dir(&app.state_file);
    let _io = lock(&app.journal_io);
    for p in paths {
        if let Ok(bytes) = std::fs::read(p.to_path(root))
            && let Err(e) =
                crate::journal::set_seen_origin(&seen, root, p, &origin, ContentHash::of(&bytes))
        {
            eprintln!("yantt: cannot store origin for {}: {e}", p.as_str());
        }
    }
}

/// Drops the recorded origins of `paths` (the handler has looked at them).
pub(crate) fn forget(app: &AppState, paths: &[VaultPath]) {
    let mut map = lock(&app.origins);
    for p in paths {
        map.remove(p);
    }
}

/// The origin of the change the handler is about to report for `p`: the recorded
/// one if it is fresh, else `External`.
pub(crate) fn take(app: &AppState, p: &VaultPath) -> ChangeOrigin {
    let found = lock(&app.origins).remove(p);
    match found {
        Some((o, t)) if t.elapsed() < EXPIRY => o,
        _ => ChangeOrigin::external(now_ms()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unrecorded_is_external_and_never_named() {
        let app = AppState::new(std::env::temp_dir().join("yantt-origin-test/state.json"));
        let p = VaultPath::from_rel("a.md").unwrap();
        let o = take(&app, &p);
        assert_eq!((o.kind, o.client, o.op), (OriginKind::External, None, None));
    }

    #[test]
    fn recorded_origin_is_consumed_once_and_expires() {
        let app = AppState::new(std::env::temp_dir().join("yantt-origin-test/state.json"));
        let p = VaultPath::from_rel("a.md").unwrap();
        let c = Caller {
            op: "replace".into(),
            client: Some("claude-code".into()),
        };
        record(
            &app,
            Path::new("/nonexistent"),
            std::slice::from_ref(&p),
            &c,
        );
        let o = take(&app, &p);
        assert_eq!(o.kind, OriginKind::Socket);
        assert_eq!(o.client.as_deref(), Some("claude-code"));
        assert_eq!(o.op.as_deref(), Some("replace"));
        assert_eq!(take(&app, &p).kind, OriginKind::External);
        // An entry older than the expiry is not used.
        lock(&app.origins).insert(
            p.clone(),
            (o, Instant::now().checked_sub(EXPIRY * 2).unwrap()),
        );
        assert_eq!(take(&app, &p).kind, OriginKind::External);
    }
}
