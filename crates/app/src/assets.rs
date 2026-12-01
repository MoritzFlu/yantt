//! Runtime scope of the webview's asset protocol (used to show note images).
//!
//! `tauri.conf.json` enables the protocol with an empty static scope; the root of
//! each notes folder opened in this session is allowed. Tauri cannot remove an
//! allowed path, and a forbidden path stays forbidden (forbid wins over allow), so
//! nothing is ever forbidden: every folder opened since the app started stays
//! allowed until restart (the user opened it; this keeps A -> B -> A and nested
//! folders working). A set of already allowed roots avoids allowing one twice.

use crate::state::{AppState, lock};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// One change of the asset protocol scope (recursive).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScopeOp {
    /// Allow files below this directory.
    Allow(PathBuf),
}

/// Applies scope changes (Tauri's `asset_protocol_scope` in the app; a recorder in tests).
pub type ScopeFn = Arc<dyn Fn(ScopeOp) + Send + Sync>;

/// Scope bookkeeping kept in [`AppState`].
#[derive(Default)]
pub struct AssetScope {
    hook: Option<ScopeFn>,
    allowed: HashSet<PathBuf>,
}

/// Installs the function that applies scope changes.
pub fn set_hook(app: &AppState, f: ScopeFn) {
    lock(&app.asset_scope).hook = Some(f);
}

/// Allows `root` (once per session); roots allowed earlier stay allowed.
/// Tauri resolves symlinks before matching, so links leaving the folder stay denied.
pub fn switch_root(app: &AppState, root: &Path) {
    let mut s = lock(&app.asset_scope);
    if s.allowed.contains(root) {
        return;
    }
    if let Some(hook) = s.hook.clone() {
        hook(ScopeOp::Allow(root.to_path_buf()));
    }
    s.allowed.insert(root.to_path_buf());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_root_is_allowed_once_and_never_forbidden() {
        let dir = tempfile::tempdir().unwrap();
        let app = AppState::isolated(dir.path().join("s.json"));
        let log = Arc::new(std::sync::Mutex::new(Vec::new()));
        let l = Arc::clone(&log);
        set_hook(&app, Arc::new(move |op| l.lock().unwrap().push(op)));
        let (a, b) = (PathBuf::from("/v/a"), PathBuf::from("/v/b"));
        switch_root(&app, &a);
        switch_root(&app, &a);
        switch_root(&app, &b);
        switch_root(&app, &a);
        assert_eq!(
            *log.lock().unwrap(),
            vec![ScopeOp::Allow(a), ScopeOp::Allow(b)]
        );
    }

    #[test]
    fn opening_a_vault_through_dispatch_allows_its_root() {
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path().join("vault");
        std::fs::create_dir(&vault).unwrap();
        let app = AppState::isolated(dir.path().join("s.json"));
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

    /// Tauri's own scope check (what the asset protocol runs per request) resolves
    /// symlinks first, so an image path that is a link inside an allowed folder
    /// but points outside is denied, and one pointing inside is allowed.
    /// The UI therefore needs no canonical-path check of its own.
    #[cfg(unix)]
    #[test]
    fn tauri_scope_denies_symlinks_leaving_the_allowed_folder() {
        use tauri::Manager;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (vault, outside) = (root.join("vault"), root.join("outside"));
        std::fs::create_dir(&vault).unwrap();
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("secret.png"), b"x").unwrap();
        std::fs::write(vault.join("real.png"), b"x").unwrap();
        std::os::unix::fs::symlink(outside.join("secret.png"), vault.join("abs.png")).unwrap();
        std::os::unix::fs::symlink("../outside/secret.png", vault.join("rel.png")).unwrap();
        std::os::unix::fs::symlink(vault.join("real.png"), vault.join("inside.png")).unwrap();
        std::os::unix::fs::symlink(&outside, vault.join("dir")).unwrap();

        let app = tauri::test::mock_app();
        let scope = app.asset_protocol_scope();
        let ops = AppState::isolated(root.join("s.json"));
        set_hook(
            &ops,
            Arc::new(move |ScopeOp::Allow(p)| scope.allow_directory(&p, true).unwrap()),
        );
        switch_root(&ops, &vault);

        let scope = app.asset_protocol_scope();
        assert!(scope.is_allowed(vault.join("real.png")));
        assert!(scope.is_allowed(vault.join("inside.png")));
        assert!(!scope.is_allowed(vault.join("abs.png")));
        assert!(!scope.is_allowed(vault.join("rel.png")));
        assert!(!scope.is_allowed(vault.join("dir/secret.png")));
        assert!(!scope.is_allowed(outside.join("secret.png")));
    }
}
