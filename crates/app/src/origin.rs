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
use yantt_core_types::{ChangeOrigin, ChangedNote, ContentHash, OriginKind, VaultPath};
use yantt_index::Index;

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
        kind: if caller.local {
            OriginKind::Local
        } else {
            OriginKind::Socket
        },
        op: Some(caller.op.clone()).filter(|o| !o.is_empty()),
        client: caller.client.clone(),
        at: now_ms(),
    };
    record_origin(app, root, paths, &origin);
}

/// Records that `origin` changed `paths` (before the handler looks at them). An
/// entry is keyed by the path and the content the file has now: it only explains a
/// change to exactly that content. Paths that cannot be read (gone) get none.
pub(crate) fn record_origin(
    app: &AppState,
    root: &Path,
    paths: &[VaultPath],
    origin: &ChangeOrigin,
) {
    let hashed: Vec<(&VaultPath, ContentHash)> = paths
        .iter()
        .filter_map(|p| {
            let bytes = std::fs::read(p.to_path(root)).ok()?;
            Some((p, ContentHash::of(&bytes)))
        })
        .collect();
    {
        let mut map = lock(&app.origins);
        map.retain(|_, (_, t)| t.elapsed() < EXPIRY);
        for (p, h) in &hashed {
            map.insert(((*p).clone(), *h), (origin.clone(), Instant::now()));
        }
    }
    let seen = crate::journal::seen_dir(&app.state_file);
    let _io = lock(&app.journal_io);
    for (p, h) in hashed {
        if let Err(e) = crate::journal::set_seen_origin(&seen, root, p, origin, h) {
            eprintln!("yantt: cannot store origin for {}: {e}", p.as_str());
        }
    }
}

/// Drops the recorded origins of `paths` (the handler has looked at them).
pub(crate) fn forget(app: &AppState, paths: &[VaultPath]) {
    lock(&app.origins).retain(|(p, _), _| !paths.contains(p));
}

/// The origin of the change the handler is about to report for `p`, whose content
/// is now `hash`: the recorded one if it is fresh and for exactly this content,
/// else `External`.
pub(crate) fn take(app: &AppState, p: &VaultPath, hash: ContentHash) -> ChangeOrigin {
    let found = lock(&app.origins).remove(&(p.clone(), hash));
    match found {
        Some((o, t)) if t.elapsed() < EXPIRY => o,
        _ => ChangeOrigin::external(now_ms()),
    }
}

/// Paths remembered in `last_origins` before the oldest half is dropped.
const REMEMBER_MAX: usize = 512;

/// Remembers that `origin` produced disk content `hash` of `p` (for [`lookup`]).
pub(crate) fn remember(app: &AppState, p: &VaultPath, hash: ContentHash, origin: &ChangeOrigin) {
    let mut map = lock(&app.last_origins);
    if map.len() >= REMEMBER_MAX {
        map.clear();
    }
    map.insert(p.clone(), (origin.clone(), hash));
}

/// Who wrote the disk content `disk` of `p`, if the app saw it; else an
/// unattributed change of unknown time.
pub(crate) fn lookup(app: &AppState, p: &VaultPath, disk: ContentHash) -> ChangeOrigin {
    match lock(&app.last_origins).get(p) {
        Some((o, h)) if *h == disk => o.clone(),
        _ => ChangeOrigin::external(0),
    }
}

/// The client that wrote the last change the app saw on `path` (a vault-relative label), if it was a socket client.
pub(crate) fn last_client(app: &AppState, path: &str) -> Option<String> {
    let p = VaultPath::from_rel(path).ok()?;
    lock(&app.last_origins)
        .get(&p)
        .and_then(|(o, _)| o.client.clone())
}

/// Longest snippet of a changed line.
const SNIPPET_MAX: usize = 120;
/// Most notes listed by [`changed_since_seen`].
const CHANGED_MAX: usize = 200;

/// 1-based first line of `now` that differs from `seen`, and that line trimmed.
pub(crate) fn first_change(seen: &str, now: &str) -> (u32, String) {
    let mut a = seen.lines();
    let mut b = now.lines();
    let mut n = 0u32;
    loop {
        n += 1;
        match (a.next(), b.next()) {
            (Some(x), Some(y)) if x == y => {}
            (_, Some(y)) => return (n, y.trim().chars().take(SNIPPET_MAX).collect()),
            (Some(_), None) => return (n, String::new()),
            (None, None) => return (n.saturating_sub(1).max(1), String::new()),
        }
    }
}

/// Closed notes whose file differs from their seen snapshot (what the user last
/// had in sync), newest first. Notes without a snapshot were never opened and
/// are not listed; changes the user made through the app (`local`) are not
/// changes "since you looked".
pub(crate) fn changed_since_seen(app: &AppState, root: &Path, index: &Index) -> Vec<ChangedNote> {
    let seen_dir = crate::journal::seen_dir(&app.state_file);
    let _io = lock(&app.journal_io);
    let mut out = Vec::new();
    for n in &index.snapshot().notes {
        let Some(seen) = crate::journal::read_seen(&seen_dir, root, &n.path) else {
            continue;
        };
        let text = seen.text.as_bytes();
        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend_from_slice(text);
        if n.hash == ContentHash::of(text) || n.hash == ContentHash::of(&bom) {
            continue;
        }
        let mtime = u64::try_from(n.mtime_ns / 1_000_000).unwrap_or(0);
        let origin = seen
            .origin
            .filter(|_| seen.origin_hash == Some(n.hash))
            .unwrap_or_else(|| ChangeOrigin::external(mtime));
        if origin.kind == OriginKind::Local {
            continue;
        }
        let Ok(bytes) = std::fs::read(n.path.to_path(root)) else {
            continue;
        };
        let (line, snippet) = first_change(&seen.text, &String::from_utf8_lossy(&bytes));
        let at = if origin.at > 0 { origin.at } else { mtime };
        out.push(ChangedNote {
            path: n.path.clone(),
            origin,
            at,
            line,
            snippet,
        });
    }
    out.sort_by(|a, b| {
        b.at.cmp(&a.at)
            .then_with(|| a.path.as_str().cmp(b.path.as_str()))
    });
    out.truncate(CHANGED_MAX);
    out
}

/// Records the current text of `path` as seen ("Keep all" of a closed note).
pub(crate) fn mark_seen(app: &AppState, root: &Path, path: &VaultPath) -> std::io::Result<()> {
    let bytes = std::fs::read(path.to_path(root))?;
    let seen = crate::journal::seen_dir(&app.state_file);
    let _io = lock(&app.journal_io);
    crate::journal::write_seen_if_synced(&seen, root, path, ContentHash::of(&bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault_with(name: &str, text: &str) -> (tempfile::TempDir, std::sync::Arc<AppState>) {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join(name), text).unwrap();
        let app = AppState::isolated(d.path().join("state/state.json"));
        (d, app)
    }

    #[test]
    fn unrecorded_is_external_and_never_named() {
        let app = AppState::isolated(std::env::temp_dir().join("yantt-origin-test/state.json"));
        let p = VaultPath::from_rel("a.md").unwrap();
        let o = take(&app, &p, ContentHash::of(b"x"));
        assert_eq!((o.kind, o.client, o.op), (OriginKind::External, None, None));
    }

    #[test]
    fn recorded_origin_is_consumed_once_and_expires() {
        let (d, app) = vault_with("a.md", "x");
        let h = ContentHash::of(b"x");
        let p = VaultPath::from_rel("a.md").unwrap();
        let c = Caller {
            op: "replace".into(),
            client: Some("claude-code".into()),
            local: false,
        };
        record(&app, d.path(), std::slice::from_ref(&p), &c);
        let o = take(&app, &p, h);
        assert_eq!(o.kind, OriginKind::Socket);
        assert_eq!(o.client.as_deref(), Some("claude-code"));
        assert_eq!(o.op.as_deref(), Some("replace"));
        assert_eq!(take(&app, &p, h).kind, OriginKind::External);
        // An entry older than the expiry is not used.
        lock(&app.origins).insert(
            (p.clone(), h),
            (o, Instant::now().checked_sub(EXPIRY * 2).unwrap()),
        );
        assert_eq!(take(&app, &p, h).kind, OriginKind::External);
    }

    #[test]
    fn an_origin_only_explains_the_content_it_was_recorded_for() {
        let (d, app) = vault_with("a.md", "x");
        let p = VaultPath::from_rel("a.md").unwrap();
        record(&app, d.path(), std::slice::from_ref(&p), &Caller::local());
        // Somebody else wrote other content before the handler looked: unattributed.
        let o = take(&app, &p, ContentHash::of(b"other"));
        assert_eq!(o.kind, OriginKind::External);
        // The entry for the recorded content is still there.
        assert_eq!(
            take(&app, &p, ContentHash::of(b"x")).kind,
            OriginKind::Local
        );
    }

    #[test]
    fn forget_drops_every_entry_of_the_paths() {
        let (d, app) = vault_with("a.md", "x");
        let p = VaultPath::from_rel("a.md").unwrap();
        record(&app, d.path(), std::slice::from_ref(&p), &Caller::local());
        forget(&app, std::slice::from_ref(&p));
        assert_eq!(
            take(&app, &p, ContentHash::of(b"x")).kind,
            OriginKind::External
        );
    }

    #[test]
    fn local_writes_are_recorded_as_local() {
        let (d, app) = vault_with("a.md", "x");
        let p = VaultPath::from_rel("a.md").unwrap();
        record(&app, d.path(), std::slice::from_ref(&p), &Caller::local());
        let o = take(&app, &p, ContentHash::of(b"x"));
        assert_eq!((o.kind, o.client, o.op), (OriginKind::Local, None, None));
    }

    #[test]
    fn lookup_needs_the_matching_disk_hash() {
        let app = AppState::isolated(std::env::temp_dir().join("yantt-origin-test/state.json"));
        let p = VaultPath::from_rel("a.md").unwrap();
        let h = ContentHash::of(b"x");
        let o = ChangeOrigin {
            kind: OriginKind::Socket,
            op: Some("replace".into()),
            client: Some("claude-code".into()),
            at: 7,
        };
        remember(&app, &p, h, &o);
        assert_eq!(lookup(&app, &p, h), o);
        assert_eq!(
            lookup(&app, &p, ContentHash::of(b"y")).kind,
            OriginKind::External
        );
        assert_eq!(lookup(&app, &VaultPath::from_rel("b.md").unwrap(), h).at, 0);
    }

    #[test]
    fn first_change_finds_the_line() {
        assert_eq!(first_change("a\nb\nc\n", "a\nB\nc\n"), (2, "B".into()));
        assert_eq!(first_change("a\n", "a\nnew\n"), (2, "new".into()));
        assert_eq!(first_change("a\nb\n", "a\n"), (2, String::new()));
    }
}
