//! Command dispatcher: maps [`Cmd`] to [`Reply`]. No Tauri types, so it is unit-testable.

use crate::journal;
use crate::post_lock::{Effects, FileWork, finish};
use crate::state::{AppState, Inner, lock, store};
use std::path::{Path, PathBuf};
use yantt_core_types::{
    ChangeOrigin, Cmd, DirEntry, DocId, Reply, ThemePayload, UiError, UiErrorKind, VaultPath,
};
use yantt_vault::assets::{pasted_image_name, store_image};
use yantt_vault::firstrun::init_vault_where;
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

/// A theme by id: a user theme (which wins over a builtin of the same id) or a builtin.
pub(crate) fn theme_payload(app: &AppState, id: &str) -> Option<ThemePayload> {
    let user = lock(&app.config).user_theme(id).cloned();
    let t = user.or_else(|| yantt_theme::builtin(id))?;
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

pub(crate) fn persist(app: &AppState, inner: &Inner) {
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
        Cmd::FlushDone { id } => {
            crate::session::flush_done(app, id);
            return Ok(Reply::Ok);
        }
        Cmd::TrayStatus => {
            return Ok(Reply::TrayStatus {
                hide_on_close: app.tray.hide_on_close(),
            });
        }
        Cmd::TakeTrayCommands => {
            return Ok(Reply::TrayCommands {
                ids: app.tray.take_commands(),
            });
        }
        Cmd::GetConfig => {
            return Ok(Reply::Config {
                config: lock(&app.config).to_payload(),
            });
        }
        Cmd::ListThemes => {
            return Ok(Reply::Themes {
                themes: lock(&app.config).themes.clone(),
            });
        }
        Cmd::OpenConfigFile { which } => {
            let path = yantt_config::ensure_file(&app.config_dir, which)
                .map_err(|e| err(UiErrorKind::Io, format!("cannot create config file: {e}")))?;
            let path = std::path::absolute(&path).unwrap_or(path);
            return Ok(Reply::Path {
                path: path.display().to_string(),
            });
        }
        _ if crate::settings_cmds::is_settings_cmd(&cmd) => {
            return crate::settings_cmds::handle(app, cmd);
        }
        Cmd::RunUserCommand {
            name,
            file,
            selection,
        } => return crate::usercmd::run_user_command(app, &name, file, selection),
        Cmd::ShowInFileManager { path } => {
            ensure_open(app);
            crate::reveal::handle(app, &path)?;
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
        Cmd::ContextReply { .. } => return crate::index_cmds::handle(app, cmd),
        _ if crate::cite_cmds::is_cite_cmd(&cmd) => {
            if matches!(cmd, Cmd::CiteLiteratureNote { .. }) {
                ensure_open(app);
            }
            return crate::cite_cmds::handle(app, cmd);
        }
        Cmd::CheckOpenDocs => {
            crate::watch::check_open_docs(app);
            return Ok(Reply::Ok);
        }
        Cmd::ClaudeInfo => return crate::claude::info(app),
        Cmd::ClaudeConfirm { path } => return crate::claude::confirm(app, &path),
        Cmd::LintDoc { id, version, text } => {
            let job = lock(&app.inner).vault.as_ref().and_then(|v| {
                v.doc(id).map(|d| crate::lint_host::LintJob {
                    id,
                    version,
                    text,
                    root: v.root().to_path_buf(),
                    file: v.root().join(d.path.as_str()),
                })
            });
            if let Some(job) = job {
                crate::lint_host::schedule(app, job);
            }
            return Ok(Reply::Ok);
        }
        Cmd::GitStatus
        | Cmd::GitEnableBackup
        | Cmd::GitInit
        | Cmd::GitSetRemote { .. }
        | Cmd::GitSetIdentity { .. }
        | Cmd::GitCommit { .. }
        | Cmd::GitPull { .. }
        | Cmd::GitPush { .. }
        | Cmd::GitFetch { .. }
        | Cmd::GitMarkResolved { .. }
        | Cmd::GitCompleteMerge { .. }
        | Cmd::GitAbortMerge { .. }
        | Cmd::OverleafAdd { .. }
        | Cmd::OverleafFolder { .. }
        | Cmd::OverleafPush { .. }
        | Cmd::RepoPrepare { .. }
        | Cmd::RepoFinish { .. }
        | Cmd::RepoDiscard { .. }
        | Cmd::RepoFolders { .. }
        | Cmd::RepoSetFolders { .. }
        | Cmd::RepoEdit { .. }
        | Cmd::RepoMove { .. }
        | Cmd::GitFlushDone { .. } => {
            ensure_open(app);
            return crate::git::handle_cmd(app, cmd);
        }
        _ if crate::runner_cmds::is_runner_cmd(&cmd) => {
            ensure_open(app);
            return crate::runner_cmds::handle(app, cmd);
        }
        _ if crate::drop_cmds::is_drop_cmd(&cmd) => {
            ensure_open(app);
            return crate::drop_cmds::handle(app, cmd);
        }
        _ if crate::todo_cmds::is_todo_cmd(&cmd) => {
            ensure_open(app);
            return crate::todo_cmds::handle(app, cmd);
        }
        _ if crate::fs_cmds::is_fs_cmd(&cmd) => {
            ensure_open(app);
            return crate::fs_cmds::handle(app, cmd);
        }
        _ if crate::index_cmds::is_index_cmd(&cmd) => {
            ensure_open(app);
            return crate::index_cmds::handle(app, cmd);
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
    finish(app, effects, reply)
}

/// Opens the persisted vault if none is open yet (the UI may ask before `GetStartup`).
fn ensure_open(app: &AppState) {
    if app.index_host().is_some() {
        return;
    }
    let mut guard = lock(&app.inner);
    let mut fx = Effects::default();
    ensure_vault(app, &mut guard, &mut fx);
    drop(guard);
    let _ = finish(app, fx, Ok(Reply::Ok));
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
            // A theme picked in the UI wins; `theme` in config.toml is the default.
            let configured = lock(&app.config).config.theme.clone();
            let id = inner
                .persisted
                .theme
                .clone()
                .or(configured)
                .unwrap_or_else(|| DEFAULT_THEME.to_owned());
            let theme = theme_payload(app, &id)
                .or_else(|| theme_payload(app, DEFAULT_THEME))
                .ok_or_else(|| err(UiErrorKind::Internal, "builtin theme missing"))?;
            let pinned =
                inner.persisted.theme.is_some() || lock(&app.config).config.theme.is_some();
            Ok(Reply::Startup {
                vault: dir.map(|d| d.display().to_string()),
                theme,
                pinned,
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
            // Nothing is created inside a repository whose metadata is not full
            // (e.g. a shared `templates` repository).
            let policy = yantt_ops::Policy::load(dir);
            let wanted = |rel: &str| {
                VaultPath::from_rel(rel)
                    .is_ok_and(|p| policy.for_path(&p) == yantt_ops::Metadata::Full)
            };
            let report = init_vault_where(&RealFs, dir, &wanted).map_err(map_vault)?;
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
            if crate::git::is_conflicted(app, &opened.path) {
                vault.set_markers(opened.id, true);
            }
            fx.files.push(FileWork::Opened {
                root: vault.root().to_path_buf(),
                path: opened.path.clone(),
            });
            Ok(Reply::Opened {
                recovery: None,
                seen_text: None,
                seen_origin: None,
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
            crate::git::note_activity(app);
            let vault = inner.vault.as_mut().ok_or_else(no_vault)?;
            // A git operation holds the repository: the text is journaled and
            // written when it ends.
            if let Some(d) = vault.doc(id) {
                let q = crate::git::QueuedSave {
                    id,
                    path: d.path.clone(),
                    version,
                    base,
                    force,
                    text: text.clone(),
                };
                if crate::git::queue_save(app, &d.path, &q) {
                    fx.files.push(FileWork::Journal {
                        root: vault.root().to_path_buf(),
                        path: d.path,
                        base,
                        text,
                        stamp: stamp(app, id, version),
                    });
                    return Ok(Reply::SaveQueued { id, version });
                }
            }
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
            // D92: a forced save (Keep mine) never trusts the client's base to prove that the
            // displaced bytes are old news: they may be the external text the user saw in the
            // conflict banner. They are always kept as a conflict copy.
            let displaced_job =
                |path, unchanged: Option<yantt_core_types::ContentHash>| crate::displaced::Job {
                    path,
                    label: label.clone(),
                    unchanged: unchanged.filter(|_| !force),
                    forced: force,
                    affected: crate::origin::last_client(app, &label),
                };
            match vault.save(id, req) {
                Ok(SaveOutcome::Saved {
                    version,
                    hash,
                    displaced,
                }) => {
                    fx.displaced = displaced
                        .into_iter()
                        .map(|p| displaced_job(p, Some(base)))
                        .collect();
                    if let Some(d) = vault.doc(id) {
                        fx.lint = Some(crate::lint_host::LintJob {
                            id,
                            version,
                            text: text.clone(),
                            root: vault.root().to_path_buf(),
                            file: vault.root().join(d.path.as_str()),
                        });
                        fx.files.push(FileWork::Saved {
                            root: vault.root().to_path_buf(),
                            path: d.path,
                            text: text.clone(),
                            disk: hash,
                            stamp: stamp(app, id, version),
                        });
                    }
                    Ok(Reply::Saved { id, version, hash })
                }
                Ok(SaveOutcome::Conflict {
                    disk,
                    disk_text,
                    displaced,
                }) => {
                    // An earlier external text: always kept as a conflict copy.
                    fx.displaced = displaced
                        .into_iter()
                        .map(|p| displaced_job(p, None))
                        .collect();
                    let origin = vault.doc(id).map_or_else(
                        || ChangeOrigin::external(0),
                        |d| crate::origin::lookup(app, &d.path, disk),
                    );
                    Ok(Reply::Conflict {
                        id,
                        disk,
                        disk_text,
                        origin,
                    })
                }
                Ok(SaveOutcome::Missing) => Ok(Reply::Missing { id }),
                Err(e) => {
                    fx.displaced = e
                        .displaced()
                        .map(|p| displaced_job(p.to_path_buf(), Some(base)))
                        .into_iter()
                        .collect();
                    Err(map_vault(e))
                }
            }
        }
        Cmd::Close { id } => {
            if let Some(v) = inner.vault.as_mut() {
                if let Some(d) = v.doc(id) {
                    fx.files.push(FileWork::Closed {
                        root: v.root().to_path_buf(),
                        disk: d.disk(),
                        path: d.path,
                    });
                }
                v.close(id);
            }
            Ok(Reply::Ok)
        }
        Cmd::Journal {
            id,
            base,
            text,
            version,
        } => {
            crate::git::note_activity(app);
            let vault = inner.vault.as_ref().ok_or_else(no_vault)?;
            let d = vault
                .doc(id)
                .ok_or_else(|| err(UiErrorKind::NotFound, "document is not open"))?;
            fx.files.push(FileWork::Journal {
                root: vault.root().to_path_buf(),
                path: d.path,
                base,
                text,
                stamp: stamp(app, id, version),
            });
            Ok(Reply::Ok)
        }
        Cmd::DiscardRecovery { path } => {
            let vault = inner.vault.as_ref().ok_or_else(no_vault)?;
            fx.files.push(FileWork::Discard {
                root: vault.root().to_path_buf(),
                path,
            });
            Ok(Reply::Ok)
        }
        Cmd::SetTheme { id } => {
            let theme = theme_payload(app, &id)
                .ok_or_else(|| err(UiErrorKind::NotFound, format!("unknown theme: {id}")))?;
            inner.persisted.theme = Some(id);
            persist(app, inner);
            Ok(Reply::Theme { theme })
        }
        Cmd::PreviewTheme { id } => {
            let theme = theme_payload(app, &id)
                .ok_or_else(|| err(UiErrorKind::NotFound, format!("unknown theme: {id}")))?;
            Ok(Reply::Theme { theme })
        }
        Cmd::GetLayouts
        | Cmd::SaveLayout { .. }
        | Cmd::LoadLayout { .. }
        | Cmd::DeleteLayout { .. } => {
            ensure_vault(app, inner, fx);
            let root = inner
                .vault
                .as_ref()
                .ok_or_else(no_vault)?
                .root()
                .to_path_buf();
            let op = crate::layouts::Op::from_cmd(cmd)?;
            fx.layouts = Some((root, op));
            Ok(Reply::Ok)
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
            let name = pasted_image_name(&note, crate::clock::now_local());
            let path = store_image(vault.fs(), vault.root(), &name, &png).map_err(map_vault)?;
            Ok(Reply::ImageSaved { path })
        }
        Cmd::ReportMetric { .. }
        | Cmd::GetMetrics
        | Cmd::GetConfig
        | Cmd::FlushDone { .. }
        | Cmd::TrayStatus
        | Cmd::TakeTrayCommands
        | Cmd::ListThemes
        | Cmd::OpenConfigFile { .. }
        | Cmd::GetSettings
        | Cmd::SetSettings { .. }
        | Cmd::ReadConfigText { .. }
        | Cmd::WriteConfigText { .. }
        | Cmd::TestZotero
        | Cmd::ClearThemeOverride
        | Cmd::ShowInFileManager { .. }
        | Cmd::RunUserCommand { .. }
        | Cmd::Search { .. }
        | Cmd::ListNotes
        | Cmd::Facets
        | Cmd::Backlinks { .. }
        | Cmd::Headings { .. }
        | Cmd::Capture { .. }
        | Cmd::RenderTemplate { .. }
        | Cmd::Complete { .. }
        | Cmd::SetMeta { .. }
        | Cmd::StripPreview { .. }
        | Cmd::StripApply { .. }
        | Cmd::Move { .. }
        | Cmd::Mkdir { .. }
        | Cmd::MoveDir { .. }
        | Cmd::Trash { .. }
        | Cmd::Restore { .. }
        | Cmd::TrashList
        | Cmd::TrashPurge { .. }
        | Cmd::CreateNote { .. }
        | Cmd::ChangedNotes
        | Cmd::MarkSeen { .. }
        | Cmd::ContextReply { .. }
        | Cmd::CheckOpenDocs
        | Cmd::LintDoc { .. }
        | Cmd::ClaudeInfo
        | Cmd::ClaudeConfirm { .. }
        | Cmd::GitStatus
        | Cmd::GitEnableBackup
        | Cmd::GitInit
        | Cmd::GitSetRemote { .. }
        | Cmd::GitSetIdentity { .. }
        | Cmd::GitCommit { .. }
        | Cmd::GitPull { .. }
        | Cmd::GitPush { .. }
        | Cmd::GitFetch { .. }
        | Cmd::GitMarkResolved { .. }
        | Cmd::GitCompleteMerge { .. }
        | Cmd::GitAbortMerge { .. }
        | Cmd::OverleafAdd { .. }
        | Cmd::OverleafFolder { .. }
        | Cmd::OverleafPush { .. }
        | Cmd::RepoPrepare { .. }
        | Cmd::RepoFinish { .. }
        | Cmd::RepoDiscard { .. }
        | Cmd::RepoFolders { .. }
        | Cmd::RepoSetFolders { .. }
        | Cmd::RepoEdit { .. }
        | Cmd::RepoMove { .. }
        | Cmd::GitFlushDone { .. }
        | Cmd::CiteSearch { .. }
        | Cmd::CiteInfo { .. }
        | Cmd::CiteRefreshLibrary
        | Cmd::CiteOpenPdf { .. }
        | Cmd::CiteLiteratureNote { .. }
        | Cmd::TodoList { .. }
        | Cmd::TodoGroups
        | Cmd::TodoParseDate { .. }
        | Cmd::TodoAdd { .. }
        | Cmd::TodoSetStatus { .. }
        | Cmd::TodoSchedule { .. }
        | Cmd::TodoEdit { .. }
        | Cmd::TodoDelete { .. }
        | Cmd::CreateNotesConfig
        | Cmd::TodoInsertAt { .. }
        | Cmd::TodoMove { .. }
        | Cmd::TodoGroupCreate { .. }
        | Cmd::TodoGroupRename { .. }
        | Cmd::TodoGroupDelete { .. }
        | Cmd::DropFiles { .. }
        | Cmd::JobList
        | Cmd::JobCancel { .. }
        | Cmd::PlotStatus { .. }
        | Cmd::PlotRun { .. }
        | Cmd::ExportBib { .. }
        | Cmd::ExportTargets
        | Cmd::ExportPandoc { .. } => unreachable!("handled above"),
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
    let seen = journal::seen_dir(&app.state_file);
    drop(std::thread::spawn(move || {
        journal::prune_seen(&seen, journal::now_secs());
    }));
    drop(crate::displaced::spawn_startup_scan(
        vault.root().to_path_buf(),
        app.conflicts_dir(),
        app.emitter(),
    ));
}

/// Journal stamp of a document at an editor version.
fn stamp(app: &AppState, id: DocId, version: u64) -> crate::journal::Stamp {
    crate::journal::Stamp {
        session: app.session,
        doc: u64::from(id.0),
        version,
    }
}

fn no_vault() -> UiError {
    err(UiErrorKind::NoVault, "no notes folder is open")
}

#[cfg(test)]
mod tests {
    use super::*;
    use yantt_core_types::{ContentHash, Recovery};

    fn app(dir: &Path) -> std::sync::Arc<AppState> {
        AppState::isolated(dir.join("state/state.json"))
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
    fn open_vault_creates_nothing_in_a_repository_without_full_metadata() {
        let d = tempfile::tempdir().unwrap();
        let v = d.path().join("notes");
        std::fs::create_dir_all(v.join("templates/.git")).unwrap();
        std::fs::write(
            v.join(".notes.toml"),
            "[[repo]]\npath = \"templates\"\nmode = \"shared\"\n",
        )
        .unwrap();
        open_vault(&app(d.path()), &v);
        assert!(!v.join("templates/note.md").exists());
        assert!(v.join("inbox").is_dir() && v.join("CLAUDE.md").is_file());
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

    /// Waits for the background displaced-file job; returns the conflict copies' texts.
    fn conflict_copies(a: &AppState, vault: &Path) -> Vec<String> {
        let leftovers = || {
            std::fs::read_dir(vault).unwrap().flatten().any(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(".yantt-displaced-")
            })
        };
        for _ in 0..200 {
            if !leftovers() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert!(!leftovers(), "displaced file was not settled");
        std::fs::read_dir(a.conflicts_dir())
            .map(|r| {
                r.flatten()
                    .map(|e| std::fs::read_to_string(e.path()).unwrap())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// 0.3 (D92): "Keep mine" is a forced save; the agent's text must survive as a conflict
    /// copy whatever base the client sends, including the disk hash it just observed.
    #[test]
    fn forced_save_keeps_agent_text_as_conflict_copy() {
        for adopt_disk_hash in [false, true] {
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
            let base = if adopt_disk_hash {
                ContentHash::of(b"agent\n")
            } else {
                hash
            };
            let r = dispatch(
                &a,
                Cmd::Save {
                    id,
                    version: 1,
                    base,
                    force: true,
                    text: "mine\n".into(),
                },
            )
            .unwrap();
            assert!(matches!(r, Reply::Saved { .. }));
            assert_eq!(std::fs::read_to_string(v.join("x.md")).unwrap(), "mine\n");
            assert_eq!(
                conflict_copies(&a, &v),
                vec!["agent\n".to_owned()],
                "adopt_disk_hash={adopt_disk_hash}"
            );
        }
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
        let Reply::Startup { vault, theme, .. } = dispatch(&a, Cmd::GetStartup).unwrap() else {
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
        let a = AppState::isolated(f.clone());
        assert!(a.inner.lock().unwrap().persisted.vault.is_none());
        std::fs::write(&f, r#"{"version":7,"vault":"/x","theme":null}"#).unwrap();
        let a = AppState::isolated(f);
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

    struct J {
        _d: tempfile::TempDir,
        app: std::sync::Arc<AppState>,
        root: PathBuf,
    }

    fn j() -> J {
        let d = tempfile::tempdir().unwrap();
        let v = d.path().join("v");
        std::fs::create_dir(&v).unwrap();
        let app = app(d.path());
        open_vault(&app, &v);
        let root = v.canonicalize().unwrap();
        J { _d: d, app, root }
    }

    fn vp(s: &str) -> VaultPath {
        VaultPath::from_rel(s).unwrap()
    }

    impl J {
        fn open(&self, name: &str) -> Reply {
            dispatch(&self.app, Cmd::Open { path: vp(name) }).unwrap()
        }
        fn entry(&self, name: &str) -> Option<journal::Entry> {
            journal::read(&self.app.journal_dir(), &self.root, &vp(name))
        }
        fn journal(&self, id: yantt_core_types::DocId, base: ContentHash, text: &str) {
            self.journal_v(id, base, text, 1);
        }
        fn journal_v(&self, id: yantt_core_types::DocId, base: ContentHash, text: &str, v: u64) {
            let r = dispatch(
                &self.app,
                Cmd::Journal {
                    id,
                    base,
                    text: text.into(),
                    version: v,
                },
            );
            assert!(matches!(r, Ok(Reply::Ok)));
        }
        fn save(&self, id: yantt_core_types::DocId, v: u64, base: ContentHash, text: &str) {
            let r = dispatch(
                &self.app,
                Cmd::Save {
                    id,
                    version: v,
                    base,
                    force: false,
                    text: text.into(),
                },
            );
            assert!(matches!(r, Ok(Reply::Saved { .. })));
        }
    }

    fn opened(r: Reply) -> (yantt_core_types::DocId, ContentHash, Option<Recovery>) {
        let Reply::Opened {
            id, hash, recovery, ..
        } = r
        else {
            panic!("not opened")
        };
        (id, hash, recovery)
    }

    #[test]
    fn journal_writes_file() {
        let t = j();
        std::fs::write(t.root.join("a.md"), "one\n").unwrap();
        let (id, h, _) = opened(t.open("a.md"));
        t.journal(id, h, "typed");
        let s = t.entry("a.md").unwrap();
        assert_eq!(
            (s.text.as_str(), s.base, s.path.as_str()),
            ("typed", h, "a.md")
        );
        assert_eq!(s.vault, t.root.display().to_string());
        assert!(s.ts > 0);
        let raw = std::fs::read_to_string(
            t.app
                .journal_dir()
                .join(format!("{}.json", journal::key(&t.root, &vp("a.md")))),
        )
        .unwrap();
        assert!(raw.contains("\"version\":1"));
    }

    #[test]
    fn save_deletes_journal_only_for_the_same_text() {
        let t = j();
        std::fs::write(t.root.join("a.md"), "one\n").unwrap();
        let (id, h, _) = opened(t.open("a.md"));
        t.journal(id, h, "newer");
        t.save(id, 1, h, "older\n");
        assert!(t.entry("a.md").is_some());
        t.journal_v(id, h, "final\n", 2);
        t.save(id, 2, ContentHash::of(b"older\n"), "final\n");
        assert!(t.entry("a.md").is_none());
    }

    #[test]
    fn late_older_journal_after_save_is_dropped() {
        let t = j();
        std::fs::write(t.root.join("a.md"), "one\n").unwrap();
        let (id, h, _) = opened(t.open("a.md"));
        t.journal_v(id, h, "B\n", 2);
        t.save(id, 2, h, "B\n");
        assert!(t.entry("a.md").is_none());
        // A late journal write of an older (or the same) version must not revive it.
        t.journal_v(id, h, "A\n", 1);
        t.journal_v(id, h, "B\n", 2);
        assert!(t.entry("a.md").is_none());
        // A newer write is accepted and clears the tombstone.
        t.journal_v(id, h, "C\n", 3);
        assert_eq!(t.entry("a.md").unwrap().text, "C\n");
        t.journal_v(id, h, "late\n", 2);
        assert_eq!(t.entry("a.md").unwrap().text, "C\n");
    }

    #[test]
    fn late_journal_of_another_doc_with_saved_text_is_dropped() {
        let t = j();
        std::fs::write(t.root.join("a.md"), "one\n").unwrap();
        let (a, h, _) = opened(t.open("a.md"));
        let (b, _, _) = opened(t.open("a.md"));
        assert_ne!(a, b);
        t.save(a, 3, h, "final\n");
        t.journal_v(b, h, "final\n", 1);
        assert!(t.entry("a.md").is_none());
        // Different text from another document is real unsaved work.
        t.journal_v(b, h, "other\n", 2);
        assert_eq!(t.entry("a.md").unwrap().text, "other\n");
    }

    #[test]
    fn journal_after_older_save_keeps_the_newer_text() {
        let t = j();
        std::fs::write(t.root.join("a.md"), "one\n").unwrap();
        let (id, h, _) = opened(t.open("a.md"));
        // The UI saved version 1 ("A"), then journaled version 2 ("B"); the
        // journal command is handled after the save.
        t.save(id, 1, h, "A\n");
        t.journal_v(id, h, "B\n", 2);
        assert_eq!(t.entry("a.md").unwrap().text, "B\n");
        // And the other order: B journaled first, then the save of A arrives.
        t.journal_v(id, h, "C\n", 4);
        t.save(id, 3, ContentHash::of(b"A\n"), "C\n");
        assert!(t.entry("a.md").is_some(), "save of v3 must not delete v4");
    }

    #[test]
    fn out_of_order_journal_writes_keep_the_newest() {
        let t = j();
        std::fs::write(t.root.join("a.md"), "one\n").unwrap();
        let (id, h, _) = opened(t.open("a.md"));
        t.journal_v(id, h, "v5", 5);
        t.journal_v(id, h, "v3", 3);
        assert_eq!(t.entry("a.md").unwrap().text, "v5");
        t.journal_v(id, h, "v6", 6);
        assert_eq!(t.entry("a.md").unwrap().text, "v6");
    }

    #[test]
    fn discard_then_late_journal_is_the_uis_call() {
        // DiscardRecovery removes the file; a later journal (new edits) writes again.
        let t = j();
        std::fs::write(t.root.join("a.md"), "one\n").unwrap();
        let (id, h, _) = opened(t.open("a.md"));
        t.journal_v(id, h, "x", 2);
        dispatch(&t.app, Cmd::DiscardRecovery { path: vp("a.md") }).unwrap();
        assert!(t.entry("a.md").is_none());
        t.journal_v(id, h, "y", 3);
        assert_eq!(t.entry("a.md").unwrap().text, "y");
    }

    #[test]
    fn concurrent_journal_and_save_never_lose_the_newest_text() {
        let t = j();
        std::fs::write(t.root.join("a.md"), "one\n").unwrap();
        let (id, h, _) = opened(t.open("a.md"));
        for round in 0..20u64 {
            let app = std::sync::Arc::clone(&t.app);
            let (v_old, v_new) = (round * 2 + 1, round * 2 + 2);
            let jt = std::thread::spawn(move || {
                dispatch(
                    &app,
                    Cmd::Journal {
                        id,
                        base: h,
                        text: format!("t{v_new}"),
                        version: v_new,
                    },
                )
                .unwrap();
            });
            // A save of the older text races with the journal of the newer one.
            let r = dispatch(
                &t.app,
                Cmd::Save {
                    id,
                    version: v_old,
                    base: h,
                    force: true,
                    text: format!("t{v_old}"),
                },
            );
            assert!(r.is_ok());
            jt.join().unwrap();
            assert_eq!(t.entry("a.md").unwrap().text, format!("t{v_new}"));
        }
    }

    #[test]
    fn open_with_journal_offers_recovery() {
        let t = j();
        std::fs::write(t.root.join("a.md"), "one\n").unwrap();
        let (id, h, _) = opened(t.open("a.md"));
        t.journal(id, h, "lost work");
        // Another session: the disk moved on.
        std::fs::write(t.root.join("a.md"), "two\n").unwrap();
        let (_, h2, rec) = opened(t.open("a.md"));
        let rec = rec.unwrap();
        assert_eq!(rec.text, "lost work");
        assert_eq!(rec.base, h);
        assert!(!rec.base_matches_disk);
        assert_ne!(h, h2);
        assert!(t.entry("a.md").is_some());
        // Same disk: base matches.
        std::fs::write(t.root.join("a.md"), "one\n").unwrap();
        let (_, _, rec) = opened(t.open("a.md"));
        assert!(rec.unwrap().base_matches_disk);
        dispatch(&t.app, Cmd::DiscardRecovery { path: vp("a.md") }).unwrap();
        assert!(t.entry("a.md").is_none());
        assert!(opened(t.open("a.md")).2.is_none());
    }

    #[test]
    fn open_with_equal_journal_deletes_it() {
        let t = j();
        std::fs::write(t.root.join("a.md"), "one\n").unwrap();
        let (id, h, _) = opened(t.open("a.md"));
        t.journal(id, h, "one\n");
        let (_, _, rec) = opened(t.open("a.md"));
        assert!(rec.is_none());
        assert!(t.entry("a.md").is_none());
    }

    fn seen_of(r: &Reply) -> Option<String> {
        let Reply::Opened { seen_text, .. } = r else {
            panic!()
        };
        seen_text.clone()
    }

    #[test]
    fn close_records_seen_and_reopen_marks_external_edit() {
        let t = j();
        std::fs::write(t.root.join("a.md"), "old\n").unwrap();
        let r = t.open("a.md");
        assert_eq!(seen_of(&r), None);
        let (id, _, _) = opened(r);
        dispatch(&t.app, Cmd::Close { id }).unwrap();
        let seen = journal::seen_dir(&t.app.state_file);
        assert_eq!(
            journal::read_seen(&seen, &t.root, &vp("a.md"))
                .unwrap()
                .text,
            "old\n"
        );
        // Unchanged: nothing to mark.
        let r = t.open("a.md");
        assert_eq!(seen_of(&r), None);
        let (id, _, _) = opened(r);
        dispatch(&t.app, Cmd::Close { id }).unwrap();
        // An agent edits the note while it is closed.
        std::fs::write(t.root.join("a.md"), "new\n").unwrap();
        let r = t.open("a.md");
        assert_eq!(seen_of(&r).as_deref(), Some("old\n"));
        // The snapshot stays until close or save overwrites it.
        assert!(journal::read_seen(&seen, &t.root, &vp("a.md")).is_some());
        let (id, h, _) = opened(r);
        t.save(id, 1, h, "mine\n");
        assert_eq!(
            journal::read_seen(&seen, &t.root, &vp("a.md"))
                .unwrap()
                .text,
            "mine\n"
        );
    }

    #[test]
    fn close_skips_seen_when_disk_moved_on_unobserved() {
        let t = j();
        std::fs::write(t.root.join("a.md"), "old\n").unwrap();
        let (id, _, _) = opened(t.open("a.md"));
        std::fs::write(t.root.join("a.md"), "ext\n").unwrap();
        dispatch(&t.app, Cmd::Close { id }).unwrap();
        let seen = journal::seen_dir(&t.app.state_file);
        assert!(journal::read_seen(&seen, &t.root, &vp("a.md")).is_none());
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;
    use serde_json::json;

    fn setup() -> (tempfile::TempDir, std::sync::Arc<AppState>) {
        let d = tempfile::tempdir().unwrap();
        for v in ["a", "b"] {
            std::fs::create_dir(d.path().join(v)).unwrap();
        }
        let a = AppState::isolated(d.path().join("state/state.json"));
        (d, a)
    }

    fn open(a: &AppState, d: &Path, v: &str) {
        dispatch(
            a,
            Cmd::OpenVault {
                path: d.join(v).display().to_string(),
            },
        )
        .unwrap();
    }

    fn get(a: &AppState) -> (Option<serde_json::Value>, Vec<String>) {
        let Reply::Layouts { current, names } = dispatch(a, Cmd::GetLayouts).unwrap() else {
            panic!()
        };
        (current, names)
    }

    fn save(a: &AppState, name: Option<&str>, layout: serde_json::Value) -> Result<Reply, UiError> {
        dispatch(
            a,
            Cmd::SaveLayout {
                name: name.map(str::to_owned),
                layout,
            },
        )
    }

    #[test]
    fn save_load_delete_and_persist() {
        let (d, a) = setup();
        open(&a, d.path(), "a");
        assert_eq!(get(&a), (None, vec![]));
        save(&a, None, json!({"x": 1})).unwrap();
        save(&a, Some("wide"), json!({"y": 2})).unwrap();
        assert_eq!(get(&a), (Some(json!({"x": 1})), vec!["wide".to_owned()]));
        let Reply::Layout { layout } = dispatch(
            &a,
            Cmd::LoadLayout {
                name: "wide".into(),
            },
        )
        .unwrap() else {
            panic!()
        };
        assert_eq!(layout, json!({"y": 2}));
        // A fresh app reads the file back.
        let b = AppState::isolated(d.path().join("state/state.json"));
        assert_eq!(get(&b).0, Some(json!({"x": 1})));
        dispatch(
            &a,
            Cmd::DeleteLayout {
                name: "wide".into(),
            },
        )
        .unwrap();
        assert_eq!(get(&a).1, Vec::<String>::new());
        let e = dispatch(
            &a,
            Cmd::LoadLayout {
                name: "wide".into(),
            },
        )
        .unwrap_err();
        assert_eq!(e.kind, UiErrorKind::NotFound);
    }

    #[test]
    fn corrupt_layouts_file_is_kept_aside() {
        let (d, a) = setup();
        let toasts = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let t2 = toasts.clone();
        a.set_emit(std::sync::Arc::new(move |e| {
            if let yantt_core_types::CoreEvent::Toast { message } = e {
                t2.lock().unwrap().push(message);
            }
        }));
        open(&a, d.path(), "a");
        let f = a.layouts_file();
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, b"{ not json").unwrap();
        save(&a, None, json!("A")).unwrap();
        let bad: Vec<_> = std::fs::read_dir(f.parent().unwrap())
            .unwrap()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("layouts.json.bad-")
            })
            .collect();
        assert_eq!(bad.len(), 1);
        assert_eq!(std::fs::read(bad[0].path()).unwrap(), b"{ not json");
        assert_eq!(get(&a).0, Some(json!("A")));
        assert_eq!(toasts.lock().unwrap().len(), 1);
    }

    #[test]
    fn layouts_are_per_vault() {
        let (d, a) = setup();
        open(&a, d.path(), "a");
        save(&a, None, json!("A")).unwrap();
        save(&a, Some("n"), json!("A")).unwrap();
        open(&a, d.path(), "b");
        assert_eq!(get(&a), (None, vec![]));
        save(&a, None, json!("B")).unwrap();
        open(&a, d.path(), "a");
        assert_eq!(get(&a), (Some(json!("A")), vec!["n".to_owned()]));
    }

    #[test]
    fn size_cap_and_names() {
        let (d, a) = setup();
        open(&a, d.path(), "a");
        let big = json!("x".repeat(crate::layouts::MAX_LAYOUT_BYTES));
        assert!(save(&a, None, big).is_err());
        assert!(save(&a, None, json!("x".repeat(1000))).is_ok());
        assert!(save(&a, Some("  "), json!(1)).is_err());
        assert!(!a.layouts_file().exists() || get(&a).1.is_empty());
    }

    #[test]
    fn needs_a_vault() {
        let d = tempfile::tempdir().unwrap();
        let a = AppState::isolated(d.path().join("state/state.json"));
        assert_eq!(
            dispatch(&a, Cmd::GetLayouts).unwrap_err().kind,
            UiErrorKind::NoVault
        );
    }
}
