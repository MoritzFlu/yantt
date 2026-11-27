//! Command dispatcher: maps [`Cmd`] to [`Reply`]. No Tauri types, so it is unit-testable.

use crate::state::{AppState, Inner, lock, store};
use std::path::{Path, PathBuf};
use yantt_core_types::{Cmd, DirEntry, Reply, ThemePayload, UiError, UiErrorKind, VaultPath};
use yantt_vault::assets::{pasted_image_name, store_image};
use yantt_vault::firstrun::init_vault;
use yantt_vault::fs::{Fs, RealFs};
use yantt_vault::{SaveOutcome, SaveRequest, Vault, VaultError};

const DEFAULT_THEME: &str = "catppuccin-mocha";

fn err(kind: UiErrorKind, message: impl Into<String>) -> UiError {
    UiError {
        kind,
        message: message.into(),
    }
}

fn map_vault(e: VaultError) -> UiError {
    let kind = match e.inner() {
        VaultError::NotFound(_) => UiErrorKind::NotFound,
        VaultError::NotUtf8(_) => UiErrorKind::NotUtf8,
        VaultError::Path(_) => UiErrorKind::InvalidPath,
        VaultError::StaleVersion(..) => UiErrorKind::StaleVersion,
        VaultError::Io { .. } | VaultError::Conflict(_) | VaultError::WithDisplaced { .. } => {
            UiErrorKind::Io
        }
    };
    err(kind, e.to_string())
}

fn theme_payload(id: &str) -> Option<ThemePayload> {
    let t = yantt_theme::builtin(id)?;
    Some(ThemePayload {
        id: id.to_owned(),
        appearance: match t.appearance {
            yantt_theme::Appearance::Light => "light",
            yantt_theme::Appearance::Dark => "dark",
        }
        .to_owned(),
        css_vars: t.css_vars(),
        xterm: serde_json::to_value(t.xterm()).unwrap_or(serde_json::Value::Null),
    })
}

fn persist(app: &AppState, inner: &Inner) {
    if let Err(e) = store(&app.state_file, &inner.persisted) {
        eprintln!("yantt: cannot write {}: {e}", app.state_file.display());
    }
}

fn open_root(path: &Path) -> Vault<RealFs> {
    let root = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    Vault::new(root, RealFs)
}

/// Executes one command.
pub fn dispatch(app: &AppState, cmd: Cmd) -> Result<Reply, UiError> {
    match cmd {
        Cmd::ReportMetric { name, value_ms } => {
            lock(&app.metrics).push((name, value_ms));
            return Ok(Reply::Ok);
        }
        Cmd::GetMetrics => {
            let (own, total) = crate::metrics::total_rss_kib();
            let mut entries = vec![
                (
                    "process_uptime_ms".to_owned(),
                    app.started.elapsed().as_secs_f64() * 1000.0,
                ),
                ("rss_self_mib".to_owned(), own as f64 / 1024.0),
                ("rss_total_mib".to_owned(), total as f64 / 1024.0),
            ];
            entries.extend(lock(&app.metrics).iter().cloned());
            return Ok(Reply::Metrics { entries });
        }
        _ => {}
    }
    // Read the clipboard before taking the lock: it can be slow and must not
    // block other commands.
    let clipboard = if matches!(cmd, Cmd::PasteImage { .. }) {
        let root_before = lock(&app.inner)
            .vault
            .as_ref()
            .map(|v| v.root().to_path_buf())
            .ok_or_else(no_vault)?;
        let png = {
            let read = *lock(&app.clipboard);
            read()
        }
        .map_err(|m| err(UiErrorKind::Clipboard, m));
        Some((root_before, png))
    } else {
        None
    };
    let mut guard = lock(&app.inner);
    let mut effects = Effects::default();
    let reply = execute(app, &mut guard, cmd, clipboard, &mut effects);
    drop(guard);
    // The lock is released: starting a watcher or a thread may block on it.
    if let Some(root) = effects.watch_root {
        crate::watch::restart(app, &root);
    }
    if let Some(job) = effects.displaced {
        drop(crate::displaced::spawn(
            job,
            app.conflicts_dir(),
            app.emitter(),
        ));
    }
    reply
}

/// Work a command leaves for after the state lock is released.
#[derive(Default)]
struct Effects {
    /// A vault was opened: watch this root.
    watch_root: Option<PathBuf>,
    /// A displaced file to examine.
    displaced: Option<crate::displaced::Job>,
}

type Clipboard = Option<(PathBuf, Result<Vec<u8>, UiError>)>;

/// Runs `cmd` with the state lock held.
fn execute(
    app: &AppState,
    inner: &mut Inner,
    cmd: Cmd,
    clipboard: Clipboard,
    fx: &mut Effects,
) -> Result<Reply, UiError> {
    match cmd {
        Cmd::GetStartup => {
            ensure_vault(app, inner, fx);
            let dir = inner.persisted.vault.clone().filter(|p| p.is_dir());
            let id = inner.persisted.theme.as_deref().unwrap_or(DEFAULT_THEME);
            let theme = theme_payload(id)
                .or_else(|| theme_payload(DEFAULT_THEME))
                .ok_or_else(|| err(UiErrorKind::Internal, "builtin theme missing"))?;
            Ok(Reply::Startup {
                vault: dir.map(|d| d.display().to_string()),
                theme,
            })
        }
        Cmd::OpenVault { path } => {
            let dir = Path::new(&path);
            if !dir.is_dir() {
                return Err(err(
                    UiErrorKind::InvalidPath,
                    format!("{path}: not an existing directory"),
                ));
            }
            let report = init_vault(&RealFs, dir).map_err(map_vault)?;
            let vault = open_root(dir);
            scan_leftovers(app, &vault);
            let root = vault.root().to_path_buf();
            inner.persisted.vault = Some(root.clone());
            inner.vault = Some(vault);
            fx.watch_root = Some(root.clone());
            persist(app, inner);
            Ok(Reply::VaultOpened {
                root: root.display().to_string(),
                created: report.created,
            })
        }
        Cmd::ListDir { dir } => {
            ensure_vault(app, inner, fx);
            let vault = inner.vault.as_ref().ok_or_else(no_vault)?;
            let abs = match &dir {
                Some(d) => d.resolve(vault.root()).map_err(|e| map_vault(e.into()))?,
                None => vault.root().to_path_buf(),
            };
            let listing = vault.fs().list(&abs).map_err(|e| {
                let kind = if e.kind() == std::io::ErrorKind::NotFound {
                    UiErrorKind::NotFound
                } else {
                    UiErrorKind::Io
                };
                err(kind, format!("{}: {e}", abs.display()))
            })?;
            let mut entries = Vec::new();
            for entry in listing.into_iter().filter(|e| !e.name.starts_with('.')) {
                let rel = match &dir {
                    Some(d) => format!("{}/{}", d.as_str(), entry.name),
                    None => entry.name.clone(),
                };
                let path = VaultPath::from_rel(&rel).map_err(|e| map_vault(e.into()))?;
                entries.push(DirEntry {
                    path,
                    name: entry.name,
                    is_dir: entry.is_dir,
                });
            }
            entries.sort_by_key(|e| (!e.is_dir, e.name.to_lowercase(), e.name.clone()));
            Ok(Reply::Dir { entries })
        }
        Cmd::Open { path } => {
            ensure_vault(app, inner, fx);
            let vault = inner.vault.as_mut().ok_or_else(no_vault)?;
            let opened = vault.open(&path).map_err(map_vault)?;
            Ok(Reply::Opened {
                id: opened.id,
                path: opened.path,
                text: opened.text,
                meta: opened.meta,
                hash: opened.hash,
            })
        }
        Cmd::Save {
            id,
            version,
            base,
            force,
            text,
        } => {
            ensure_vault(app, inner, fx);
            let vault = inner.vault.as_mut().ok_or_else(no_vault)?;
            let label = vault
                .doc(id)
                .map_or_else(String::new, |d| d.path.as_str().to_owned());
            let req = SaveRequest {
                version,
                base,
                text: &text,
                force,
            };
            // A displaced file may come with any outcome, errors included: bytes of an
            // external edit that must not be left unexamined.
            let displaced_job = |path, unchanged| crate::displaced::Job {
                path,
                label: label.clone(),
                unchanged,
            };
            match vault.save(id, req) {
                Ok(SaveOutcome::Saved {
                    version,
                    hash,
                    displaced,
                }) => {
                    fx.displaced = displaced.map(|p| displaced_job(p, Some(base)));
                    Ok(Reply::Saved { id, version, hash })
                }
                Ok(SaveOutcome::Conflict {
                    disk,
                    disk_text,
                    displaced,
                }) => {
                    // An earlier external text: always kept as a conflict copy.
                    fx.displaced = displaced.map(|p| displaced_job(p, None));
                    Ok(Reply::Conflict {
                        id,
                        disk,
                        disk_text,
                    })
                }
                Ok(SaveOutcome::Missing) => Ok(Reply::Missing { id }),
                Err(e) => {
                    fx.displaced = e
                        .displaced()
                        .map(|p| displaced_job(p.to_path_buf(), Some(base)));
                    Err(map_vault(e))
                }
            }
        }
        Cmd::Close { id } => {
            if let Some(v) = inner.vault.as_mut() {
                v.close(id);
            }
            Ok(Reply::Ok)
        }
        Cmd::SetTheme { id } => {
            let theme = theme_payload(&id)
                .ok_or_else(|| err(UiErrorKind::NotFound, format!("unknown theme: {id}")))?;
            inner.persisted.theme = Some(id);
            persist(app, inner);
            Ok(Reply::Theme { theme })
        }
        Cmd::PasteImage { note } => {
            ensure_vault(app, inner, fx);
            let vault = inner.vault.as_ref().ok_or_else(no_vault)?;
            let (root_before, png) =
                clipboard.ok_or_else(|| err(UiErrorKind::Internal, "clipboard not read"))?;
            // The lock was released while reading the clipboard; refuse to
            // write into a different vault than the one the paste started in.
            if vault.root() != root_before {
                return Err(err(
                    UiErrorKind::Internal,
                    "Notes folder changed while pasting; nothing was saved",
                ));
            }
            let png = png?;
            let name = pasted_image_name(&note, crate::clock::now_utc());
            let path = store_image(vault.fs(), vault.root(), &name, &png).map_err(map_vault)?;
            Ok(Reply::ImageSaved { path })
        }
        Cmd::ReportMetric { .. } | Cmd::GetMetrics => unreachable!("handled above"),
    }
}

/// Opens the persisted notes folder on first use. Views restored from the
/// saved layout may dispatch before `GetStartup`.
fn ensure_vault(app: &AppState, inner: &mut Inner, fx: &mut Effects) {
    if inner.vault.is_none()
        && let Some(d) = inner.persisted.vault.clone().filter(|p| p.is_dir())
    {
        let vault = open_root(&d);
        scan_leftovers(app, &vault);
        fx.watch_root = Some(vault.root().to_path_buf());
        inner.vault = Some(vault);
    }
}

/// Handles `.yantt-displaced-*` files left by an earlier run, in the background.
fn scan_leftovers(app: &AppState, vault: &Vault<RealFs>) {
    drop(crate::displaced::spawn_startup_scan(
        vault.root().to_path_buf(),
        app.conflicts_dir(),
        app.emitter(),
    ));
}

fn no_vault() -> UiError {
    err(UiErrorKind::NoVault, "no notes folder is open")
}

#[cfg(test)]
mod tests {
    use super::*;
    use yantt_core_types::{ContentHash, DocId};

    fn app(dir: &Path) -> std::sync::Arc<AppState> {
        AppState::new(dir.join("state/state.json"))
    }

    fn open_vault(a: &AppState, v: &Path) {
        dispatch(
            a,
            Cmd::OpenVault {
                path: v.display().to_string(),
            },
        )
        .unwrap();
    }

    #[test]
    fn open_vault_creates_templates_and_persists() {
        let d = tempfile::tempdir().unwrap();
        let v = d.path().join("notes");
        std::fs::create_dir(&v).unwrap();
        let a = app(d.path());
        let reply = dispatch(
            &a,
            Cmd::OpenVault {
                path: v.display().to_string(),
            },
        )
        .unwrap();
        let Reply::VaultOpened { created, .. } = reply else {
            panic!("wrong reply")
        };
        assert!(created.contains(&"templates/note.md".to_owned()));
        assert!(v.join("templates/note.md").is_file());
        let persisted = crate::state::load(&a.state_file);
        assert_eq!(persisted.vault, Some(v.canonicalize().unwrap()));
        // A fresh app picks the vault up.
        let b = app(d.path());
        let Reply::Startup { vault, .. } = dispatch(&b, Cmd::GetStartup).unwrap() else {
            panic!()
        };
        assert_eq!(vault, Some(v.canonicalize().unwrap().display().to_string()));
        assert!(dispatch(&b, Cmd::ListDir { dir: None }).is_ok());
    }

    #[test]
    fn open_vault_rejects_missing_dir() {
        let d = tempfile::tempdir().unwrap();
        let a = app(d.path());
        let error = dispatch(
            &a,
            Cmd::OpenVault {
                path: d.path().join("nope").display().to_string(),
            },
        )
        .unwrap_err();
        assert_eq!(error.kind, UiErrorKind::InvalidPath);
    }

    #[test]
    fn list_dir_hides_dotfiles_and_sorts() {
        let d = tempfile::tempdir().unwrap();
        let v = d.path().join("n");
        std::fs::create_dir(&v).unwrap();
        std::fs::write(v.join(".hidden"), "").unwrap();
        std::fs::write(v.join("b.md"), "").unwrap();
        std::fs::write(v.join("A.md"), "").unwrap();
        std::fs::create_dir(v.join("zdir")).unwrap();
        let a = app(d.path());
        open_vault(&a, &v);
        let Reply::Dir { entries } = dispatch(&a, Cmd::ListDir { dir: None }).unwrap() else {
            panic!()
        };
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "assets",
                "inbox",
                "templates",
                "zdir",
                "A.md",
                "b.md",
                "CLAUDE.md"
            ]
        );
        let sub = dispatch(
            &a,
            Cmd::ListDir {
                dir: Some(VaultPath::from_rel("templates").unwrap()),
            },
        )
        .unwrap();
        let Reply::Dir { entries } = sub else {
            panic!()
        };
        assert!(
            entries
                .iter()
                .any(|e| e.path.as_str() == "templates/note.md")
        );
    }

    #[test]
    fn open_save_round_trip_and_stale() {
        let d = tempfile::tempdir().unwrap();
        let v = d.path().join("n");
        std::fs::create_dir(&v).unwrap();
        std::fs::write(v.join("x.md"), "old\n").unwrap();
        let a = app(d.path());
        open_vault(&a, &v);
        let path = VaultPath::from_rel("x.md").unwrap();
        let Reply::Opened { id, text, hash, .. } = dispatch(&a, Cmd::Open { path }).unwrap() else {
            panic!()
        };
        assert_eq!(text, "old\n");
        let reply = dispatch(
            &a,
            Cmd::Save {
                id,
                version: 1,
                base: hash,
                force: false,
                text: "new\n".into(),
            },
        )
        .unwrap();
        assert!(matches!(reply, Reply::Saved { version: 1, .. }));
        assert_eq!(std::fs::read_to_string(v.join("x.md")).unwrap(), "new\n");
        let Reply::Saved { hash: new_hash, .. } = reply else {
            panic!()
        };
        assert_eq!(new_hash, ContentHash::of(b"new\n"));
        let error = dispatch(
            &a,
            Cmd::Save {
                id,
                version: 1,
                base: ContentHash::of(b""),
                force: false,
                text: "z".into(),
            },
        )
        .unwrap_err();
        assert_eq!(error.kind, UiErrorKind::StaleVersion);
        assert!(matches!(dispatch(&a, Cmd::Close { id }), Ok(Reply::Ok)));
        let error = dispatch(
            &a,
            Cmd::Save {
                id: DocId(99),
                version: 1,
                base: ContentHash::of(b""),
                force: false,
                text: String::new(),
            },
        )
        .unwrap_err();
        assert_eq!(error.kind, UiErrorKind::NotFound);
    }

    #[test]
    fn save_conflict_force_and_missing() {
        let d = tempfile::tempdir().unwrap();
        let v = d.path().join("n");
        std::fs::create_dir(&v).unwrap();
        std::fs::write(v.join("x.md"), "old\n").unwrap();
        let a = app(d.path());
        open_vault(&a, &v);
        let path = VaultPath::from_rel("x.md").unwrap();
        let Reply::Opened { id, hash, .. } = dispatch(&a, Cmd::Open { path }).unwrap() else {
            panic!()
        };
        std::fs::write(v.join("x.md"), "agent\n").unwrap();
        let save = |version, base, force| Cmd::Save {
            id,
            version,
            base,
            force,
            text: "mine\n".into(),
        };
        let r = dispatch(&a, save(1, hash, false)).unwrap();
        let Reply::Conflict {
            disk, disk_text, ..
        } = r
        else {
            panic!("expected conflict")
        };
        assert_eq!(disk, ContentHash::of(b"agent\n"));
        assert_eq!(disk_text.as_deref(), Some("agent\n"));
        assert_eq!(std::fs::read_to_string(v.join("x.md")).unwrap(), "agent\n");
        // With the disk hash as base the save goes through.
        let r = dispatch(&a, save(2, disk, false)).unwrap();
        assert!(matches!(r, Reply::Saved { version: 2, .. }));
        // Force overrides a stale base.
        let r = dispatch(&a, save(3, hash, true)).unwrap();
        assert!(matches!(r, Reply::Saved { version: 3, .. }));
    }

    #[test]
    fn save_cleans_up_displaced_file_in_background() {
        let d = tempfile::tempdir().unwrap();
        let v = d.path().join("n");
        std::fs::create_dir(&v).unwrap();
        std::fs::write(v.join("x.md"), "old\n").unwrap();
        let a = app(d.path());
        open_vault(&a, &v);
        let path = VaultPath::from_rel("x.md").unwrap();
        let Reply::Opened { id, hash, .. } = dispatch(&a, Cmd::Open { path }).unwrap() else {
            panic!()
        };
        let r = dispatch(
            &a,
            Cmd::Save {
                id,
                version: 1,
                base: hash,
                force: false,
                text: "new\n".into(),
            },
        )
        .unwrap();
        assert!(matches!(r, Reply::Saved { .. }));
        let leftovers = || {
            std::fs::read_dir(&v).unwrap().flatten().any(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(".yantt-displaced-")
            })
        };
        for _ in 0..100 {
            if !leftovers() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(!leftovers());
        assert!(!a.conflicts_dir().exists());
    }

    #[test]
    fn no_vault_errors() {
        let d = tempfile::tempdir().unwrap();
        let a = app(d.path());
        let error = dispatch(&a, Cmd::ListDir { dir: None }).unwrap_err();
        assert_eq!(error.kind, UiErrorKind::NoVault);
    }

    #[test]
    fn set_theme() {
        let d = tempfile::tempdir().unwrap();
        let a = app(d.path());
        let error = dispatch(&a, Cmd::SetTheme { id: "nope".into() }).unwrap_err();
        assert_eq!(error.kind, UiErrorKind::NotFound);
        let reply = dispatch(
            &a,
            Cmd::SetTheme {
                id: "catppuccin-latte".into(),
            },
        )
        .unwrap();
        let Reply::Theme { theme } = reply else {
            panic!()
        };
        assert_eq!(theme.appearance, "light");
        assert_eq!(
            crate::state::load(&a.state_file).theme.as_deref(),
            Some("catppuccin-latte")
        );
    }

    #[test]
    fn startup_defaults() {
        let d = tempfile::tempdir().unwrap();
        let a = app(d.path());
        let Reply::Startup { vault, theme } = dispatch(&a, Cmd::GetStartup).unwrap() else {
            panic!()
        };
        assert!(vault.is_none());
        assert_eq!(theme.id, "catppuccin-mocha");
        assert_eq!(theme.appearance, "dark");
        assert!(theme.xterm.get("background").is_some());
    }

    #[test]
    fn corrupt_state_gives_defaults() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("state/state.json");
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, "{not json").unwrap();
        let a = AppState::new(f.clone());
        assert!(a.inner.lock().unwrap().persisted.vault.is_none());
        std::fs::write(&f, r#"{"version":7,"vault":"/x","theme":null}"#).unwrap();
        let a = AppState::new(f);
        assert!(a.inner.lock().unwrap().persisted.vault.is_none());
    }

    #[test]
    fn metrics_and_paste() {
        let d = tempfile::tempdir().unwrap();
        let a = app(d.path());
        dispatch(
            &a,
            Cmd::ReportMetric {
                name: "m".into(),
                value_ms: 2.0,
            },
        )
        .unwrap();
        let Reply::Metrics { entries } = dispatch(&a, Cmd::GetMetrics).unwrap() else {
            panic!()
        };
        assert_eq!(entries[0].0, "process_uptime_ms");
        assert_eq!(entries[1].0, "rss_self_mib");
        assert_eq!(entries[3], ("m".to_owned(), 2.0));
    }

    #[test]
    fn paste_image() {
        let d = tempfile::tempdir().unwrap();
        let v = d.path().join("n");
        std::fs::create_dir(&v).unwrap();
        let a = app(d.path());
        let cmd = || Cmd::PasteImage {
            note: VaultPath::from_rel("a.md").unwrap(),
        };
        assert_eq!(dispatch(&a, cmd()).unwrap_err().kind, UiErrorKind::NoVault);
        open_vault(&a, &v);
        *a.clipboard.lock().unwrap() = || Err("No image in the clipboard (fake)".into());
        let error = dispatch(&a, cmd()).unwrap_err();
        assert_eq!(error.kind, UiErrorKind::Clipboard);
        *a.clipboard.lock().unwrap() = || Ok(b"\x89PNG fake".to_vec());
        let Reply::ImageSaved { path } = dispatch(&a, cmd()).unwrap() else {
            panic!()
        };
        assert!(path.as_str().starts_with("assets/a-"));
        assert!(path.as_str().ends_with(".png"));
        assert_eq!(
            std::fs::read(v.canonicalize().unwrap().join(path.as_str())).unwrap(),
            b"\x89PNG fake"
        );
    }

    #[test]
    fn id_from_previous_vault_cannot_overwrite_new_vault() {
        let d = tempfile::tempdir().unwrap();
        let v1 = d.path().join("one");
        let v2 = d.path().join("two");
        std::fs::create_dir(&v1).unwrap();
        std::fs::create_dir(&v2).unwrap();
        std::fs::write(v1.join("a.md"), "a\n").unwrap();
        std::fs::write(v2.join("b.md"), "b\n").unwrap();
        let app = app(d.path());
        open_vault(&app, &v1);
        let Reply::Opened { id: id_a, .. } = dispatch(
            &app,
            Cmd::Open {
                path: VaultPath::from_rel("a.md").unwrap(),
            },
        )
        .unwrap() else {
            panic!()
        };
        open_vault(&app, &v2);
        let Reply::Opened { id: id_b, .. } = dispatch(
            &app,
            Cmd::Open {
                path: VaultPath::from_rel("b.md").unwrap(),
            },
        )
        .unwrap() else {
            panic!()
        };
        assert_ne!(id_a, id_b);
        let error = dispatch(
            &app,
            Cmd::Save {
                id: id_a,
                version: 1,
                base: ContentHash::of(b""),
                force: false,
                text: "evil\n".into(),
            },
        )
        .unwrap_err();
        assert_eq!(error.kind, UiErrorKind::NotFound);
        assert_eq!(std::fs::read_to_string(v2.join("b.md")).unwrap(), "b\n");
    }
}
