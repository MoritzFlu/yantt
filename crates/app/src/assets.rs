//! Runtime scope of the webview's asset protocol (used to show note images).
//!
//! `tauri.conf.json` enables the protocol with an empty static scope; the open
//! vault root is allowed when a vault is opened. Tauri cannot remove an allowed
//! path: leaving a vault *forbids* its root, and a forbidden path stays forbidden
//! (forbid wins over allow) until the app restarts, so images of a vault that was
//! left earlier in the same run are not shown after returning to it.

use crate::state::{AppState, lock};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// One change of the asset protocol scope (both recursive).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScopeOp {
    /// Allow files below this directory.
    Allow(PathBuf),
    /// Forbid files below this directory.
    Forbid(PathBuf),
}

/// Applies scope changes (Tauri's `asset_protocol_scope` in the app; a recorder in tests).
pub type ScopeFn = Arc<dyn Fn(ScopeOp) + Send + Sync>;

/// Scope bookkeeping kept in [`AppState`].
#[derive(Default)]
pub struct AssetScope {
    hook: Option<ScopeFn>,
    current: Option<PathBuf>,
}

/// Installs the function that applies scope changes.
pub fn set_hook(app: &AppState, f: ScopeFn) {
    lock(&app.asset_scope).hook = Some(f);
}

/// Makes `root` the only allowed directory: forbids the previous root, then allows
/// the new one. Tauri resolves symlinks before matching, so links leaving the vault stay denied.
pub fn switch_root(app: &AppState, root: &Path) {
    let mut s = lock(&app.asset_scope);
    if s.current.as_deref() == Some(root) {
        return;
    }
    let Some(hook) = s.hook.clone() else {
        s.current = Some(root.to_path_buf());
        return;
    };
    if let Some(old) = s.current.take() {
        hook(ScopeOp::Forbid(old));
    }
    hook(ScopeOp::Allow(root.to_path_buf()));
    s.current = Some(root.to_path_buf());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_allows_switch_forbids_old_first_and_reopen_is_a_noop() {
        let dir = tempfile::tempdir().unwrap();
        let app = AppState::new(dir.path().join("s.json"));
        let log = Arc::new(std::sync::Mutex::new(Vec::new()));
        let l = Arc::clone(&log);
        set_hook(&app, Arc::new(move |op| l.lock().unwrap().push(op)));
        let (a, b) = (PathBuf::from("/v/a"), PathBuf::from("/v/b"));
        switch_root(&app, &a);
        switch_root(&app, &a);
        switch_root(&app, &b);
        assert_eq!(
            *log.lock().unwrap(),
            vec![
                ScopeOp::Allow(a.clone()),
                ScopeOp::Forbid(a),
                ScopeOp::Allow(b)
            ]
        );
    }

    #[test]
    fn opening_a_vault_through_dispatch_allows_its_root() {
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path().join("vault");
        std::fs::create_dir(&vault).unwrap();
        let app = AppState::new(dir.path().join("s.json"));
        let log = Arc::new(std::sync::Mutex::new(Vec::new()));
        let l = Arc::clone(&log);
        set_hook(&app, Arc::new(move |op| l.lock().unwrap().push(op)));
        crate::dispatch::dispatch(
            &app,
            yantt_core_types::Cmd::OpenVault {
                path: vault.display().to_string(),
            },
        )
        .unwrap();
        drop(lock(&app.watcher).take());
        let root = vault.canonicalize().unwrap();
        assert_eq!(*log.lock().unwrap(), vec![ScopeOp::Allow(root)]);
    }
}
