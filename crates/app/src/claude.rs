//! Which `claude` program "Claude: Send Selection" starts, and whether the user agreed to run it (D103).
//!
//! The program is resolved to an absolute path: `[terminal] claude`, else `YANTT_CLAUDE_BIN` (used by
//! the test harness, which must never reach the real program), else the first `claude` on `PATH`.
//! The first launch of each resolved path needs the user's confirmation, remembered per path in
//! `state.json`; a different path asks again. The terminal refuses to start an unconfirmed `claude`
//! whatever the UI does.

use crate::state::{AppState, lock};
use std::path::{Path, PathBuf};
use yantt_core_types::{Reply, UiError, UiErrorKind};

/// Environment variable that names the `claude` program (used by the test harness).
pub const ENV_BIN: &str = "YANTT_CLAUDE_BIN";

fn executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// The first executable `name` on `path_var` (a `PATH` value), as an absolute path.
pub fn lookup(name: &str, path_var: &std::ffi::OsStr) -> Option<PathBuf> {
    std::env::split_paths(path_var)
        .filter(|d| d.is_absolute())
        .map(|d| d.join(name))
        .find(|p| executable(p))
}

/// The program to run for `claude`, or `None` when there is none (not installed, or a configured
/// path that does not exist). `configured` is `[terminal] claude`.
pub fn resolve(configured: Option<&str>) -> Option<PathBuf> {
    let pick = |s: &str| {
        let p = PathBuf::from(s);
        (p.is_absolute() && executable(&p)).then_some(p)
    };
    if let Some(c) = configured.filter(|c| !c.trim().is_empty()) {
        return pick(c.trim());
    }
    if let Some(v) = std::env::var_os(ENV_BIN) {
        return pick(&v.to_string_lossy());
    }
    lookup("claude", &std::env::var_os("PATH")?)
}

fn configured(app: &AppState) -> Option<String> {
    lock(&app.config).config.terminal.claude.clone()
}

/// Whether the user agreed to run exactly this path.
pub fn confirmed(app: &AppState, path: &Path) -> bool {
    lock(&app.inner)
        .persisted
        .claude_confirmed
        .iter()
        .any(|p| Path::new(p) == path)
}

/// `Cmd::ClaudeInfo`: the resolved program, the folder it would start in, and whether it is confirmed.
pub fn info(app: &AppState) -> Result<Reply, UiError> {
    let folder = lock(&app.inner)
        .vault
        .as_ref()
        .map(|v| v.root().display().to_string())
        .ok_or_else(|| UiError {
            kind: UiErrorKind::NoVault,
            message: "no notes folder is open".to_owned(),
        })?;
    let path = resolve(configured(app).as_deref());
    let confirmed = path.as_deref().is_some_and(|p| confirmed(app, p));
    Ok(Reply::ClaudeInfo {
        path: path.map(|p| p.display().to_string()),
        folder,
        confirmed,
    })
}

/// `Cmd::ClaudeConfirm`: remembers the user's agreement to run `path` (it must be what `claude` resolves to now).
pub fn confirm(app: &AppState, path: &str) -> Result<Reply, UiError> {
    let now = resolve(configured(app).as_deref());
    if now.as_deref() != Some(Path::new(path)) {
        return Err(UiError {
            kind: UiErrorKind::Command,
            message: "claude resolves to a different program now; start it again".to_owned(),
        });
    }
    let mut g = lock(&app.inner);
    if !g.persisted.claude_confirmed.iter().any(|p| p == path) {
        g.persisted.claude_confirmed.push(path.to_owned());
        if let Err(e) = crate::state::store(&app.state_file, &g.persisted) {
            eprintln!("yantt: cannot write {}: {e}", app.state_file.display());
        }
    }
    Ok(Reply::Ok)
}

/// Terminal gate: replaces a bare `claude` by its resolved path and refuses an unconfirmed one.
/// Other programs pass unchanged.
pub fn gate(app: &AppState, argv: &mut [String]) -> Result<(), UiError> {
    let Some(first) = argv.first_mut() else {
        return Ok(());
    };
    if Path::new(first.as_str())
        .file_name()
        .is_none_or(|n| n != "claude")
    {
        return Ok(());
    }
    let bare = first == "claude";
    let path = if bare {
        resolve(configured(app).as_deref())
    } else {
        Some(PathBuf::from(first.as_str()))
    };
    let Some(path) = path else {
        return Err(UiError {
            kind: UiErrorKind::Command,
            message: "claude was not found: install it, or set [terminal] claude in config.toml"
                .to_owned(),
        });
    };
    if !confirmed(app, &path) {
        return Err(UiError {
            kind: UiErrorKind::Command,
            message: format!("{} has not been confirmed yet", path.display()),
        });
    }
    *first = path.display().to_string();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn exe(dir: &Path, name: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    #[test]
    fn lookup_finds_the_first_executable_and_skips_relative_entries() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        std::fs::write(a.path().join("claude"), "not executable").unwrap();
        let want = exe(b.path(), "claude");
        let path = std::env::join_paths([Path::new("rel"), a.path(), b.path()]).unwrap();
        assert_eq!(lookup("claude", &path), Some(want));
        assert_eq!(lookup("nope", &path), None);
    }

    #[test]
    fn configured_path_wins_and_must_be_an_absolute_executable() {
        let d = tempfile::tempdir().unwrap();
        let p = exe(d.path(), "myclaude");
        assert_eq!(resolve(Some(&p.display().to_string())), Some(p));
        assert_eq!(resolve(Some("/nonexistent/claude")), None);
        assert_eq!(resolve(Some("claude")), None);
    }
}
