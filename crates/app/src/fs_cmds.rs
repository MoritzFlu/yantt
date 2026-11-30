//! Explorer file operations that are not note edits: new folder, folder rename/move and
//! the trash (D104).
//!
//! Deleting never removes bytes: the item moves to `<vault>/.trash/<unix-ms>/<path>`
//! (hidden from the Explorer and the index like every dot folder) and `restore` is its
//! undo. A folder move moves every note through the operations layer, so links are fixed
//! exactly as for a single note.

use crate::socket::Caller;
use crate::state::AppState;
use crate::watch::WatchEvent;
use std::path::{Path, PathBuf};
use yantt_core_types::{Cmd, Reply, UiError, UiErrorKind, VaultPath};
use yantt_ops::{Request, Response};
use yantt_vault::fs::{Fs, RealFs};

/// Name of the vault's trash folder.
pub const TRASH_DIR: &str = ".trash";

pub(crate) fn is_fs_cmd(cmd: &Cmd) -> bool {
    matches!(
        cmd,
        Cmd::Mkdir { .. }
            | Cmd::MoveDir { .. }
            | Cmd::Trash { .. }
            | Cmd::Restore { .. }
            | Cmd::TrashList
            | Cmd::TrashPurge { .. }
    )
}

fn err(kind: UiErrorKind, message: impl Into<String>) -> UiError {
    UiError {
        kind,
        message: message.into(),
    }
}

fn io(path: &str, e: &std::io::Error) -> UiError {
    err(UiErrorKind::Io, format!("{path}: {e}"))
}

fn is_md(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".md")
}

fn join(dir: &VaultPath, name: &str) -> Result<VaultPath, UiError> {
    VaultPath::from_rel(&format!("{}/{name}", dir.as_str()))
        .map_err(|e| err(UiErrorKind::InvalidPath, e.to_string()))
}

/// Files below `dir` (relative to it), depth first, directories listed after their files.
fn walk(fs: &RealFs, abs: &Path, rel: &str, files: &mut Vec<String>, dirs: &mut Vec<String>) {
    let Ok(list) = fs.list(abs) else { return };
    for e in list {
        let r = if rel.is_empty() {
            e.name.clone()
        } else {
            format!("{rel}/{}", e.name)
        };
        if e.is_dir {
            walk(fs, &abs.join(&e.name), &r, files, dirs);
            dirs.push(r);
        } else {
            files.push(r);
        }
    }
}

fn after(app: &AppState, events: &[WatchEvent]) {
    if let Some(host) = app.index_host()
        && let Some(index) = host.index()
    {
        crate::socket::after_events(Some(app), &host, &index, events, Some(&Caller::local()));
    }
}

pub(crate) fn handle(app: &AppState, cmd: Cmd) -> Result<Reply, UiError> {
    let host = app
        .index_host()
        .ok_or_else(|| err(UiErrorKind::NoVault, "no notes folder is open"))?;
    let root = host.root().to_path_buf();
    let fs = RealFs;
    let guard = |p: &VaultPath| {
        fs.guard(&root, p)
            .map_err(|e| err(UiErrorKind::InvalidPath, e.to_string()))
    };
    match cmd {
        Cmd::Mkdir { path } => {
            let abs = guard(&path)?;
            if fs.exists(&abs) {
                return Err(err(
                    UiErrorKind::Io,
                    format!("{} already exists", path.as_str()),
                ));
            }
            fs.create_dir_all(&abs).map_err(|e| io(path.as_str(), &e))?;
            Ok(Reply::Ok)
        }
        Cmd::MoveDir { from, to } => move_dir(app, &host, &root, &from, &to),
        Cmd::Trash { path } => {
            let abs = guard(&path)?;
            if !fs.exists(&abs) {
                return Err(err(UiErrorKind::NotFound, path.as_str()));
            }
            let mut stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis());
            // One stamp per item: two deletes within a millisecond must not share a folder.
            while fs.exists(&root.join(TRASH_DIR).join(stamp.to_string())) {
                stamp += 1;
            }
            let id = format!("{stamp}/{}", path.as_str());
            let dest = root.join(TRASH_DIR).join(&id);
            if let Some(d) = dest.parent() {
                fs.create_dir_all(d).map_err(|e| io(&id, &e))?;
            }
            let is_dir = abs.is_dir();
            fs.rename(&abs, &dest, true)
                .map_err(|e| io(path.as_str(), &e))?;
            // What was deleted, for the Trash view (a path alone cannot tell a folder from a note).
            let _ = fs.write_atomic(
                &root.join(TRASH_DIR).join(format!("{stamp}.meta")),
                format!(
                    "{}\n{}\n",
                    if is_dir { "dir" } else { "file" },
                    path.as_str()
                )
                .as_bytes(),
            );
            after(app, &[WatchEvent::Removed(abs)]);
            Ok(Reply::Trashed { path, trash: id })
        }
        Cmd::Restore { trash, to } => {
            valid_trash_id(&trash)?;
            let src = root.join(TRASH_DIR).join(&trash);
            if !fs.exists(&src) {
                return Err(err(UiErrorKind::NotFound, "the trashed item is gone"));
            }
            let abs = guard(&to)?;
            if fs.exists(&abs) {
                return Err(err(
                    UiErrorKind::Io,
                    format!("{} exists; restore cancelled", to.as_str()),
                ));
            }
            if let Some(d) = abs.parent() {
                fs.create_dir_all(d).map_err(|e| io(to.as_str(), &e))?;
            }
            fs.rename(&src, &abs, true)
                .map_err(|e| io(to.as_str(), &e))?;
            prune_trash(&root, &trash);
            after(app, &[WatchEvent::Changed(abs)]);
            Ok(Reply::Restored { path: to })
        }
        Cmd::TrashList => Ok(Reply::TrashItems {
            items: list_trash(&fs, &root),
        }),
        Cmd::TrashPurge { trash } => {
            let id = valid_trash_id(&trash)?;
            let stamp = id.split('/').next().unwrap_or_default();
            let dir = root.join(TRASH_DIR).join(stamp);
            if !dir.is_dir() {
                return Err(err(UiErrorKind::NotFound, "the trashed item is gone"));
            }
            std::fs::remove_dir_all(&dir).map_err(|e| io(&trash, &e))?;
            let _ = std::fs::remove_file(root.join(TRASH_DIR).join(format!("{stamp}.meta")));
            Ok(Reply::Ok)
        }
        _ => Err(err(UiErrorKind::Internal, "not a file command")),
    }
}

fn valid_trash_id(trash: &str) -> Result<&str, UiError> {
    if trash
        .split('/')
        .any(|c| c.is_empty() || c == "." || c == "..")
        || trash.starts_with('/')
    {
        return Err(err(UiErrorKind::InvalidPath, "bad trash id"));
    }
    Ok(trash)
}

/// After a restore: removes the folders (and the meta file) the item left empty in the trash.
fn prune_trash(root: &Path, id: &str) {
    let trash = root.join(TRASH_DIR);
    let mut dir = trash.join(id);
    while dir.pop() && dir != trash {
        if std::fs::remove_dir(&dir).is_err() {
            return;
        }
    }
    if let Some(stamp) = id.split('/').next() {
        let _ = std::fs::remove_file(trash.join(format!("{stamp}.meta")));
    }
}

/// The items in `.trash/`, newest first. Items trashed before the meta files existed are
/// recognised by walking down the single-child chain below their stamp.
fn list_trash(fs: &RealFs, root: &Path) -> Vec<yantt_core_types::TrashItem> {
    let trash = root.join(TRASH_DIR);
    let mut items = Vec::new();
    let Ok(stamps) = fs.list(&trash) else {
        return items;
    };
    for st in stamps.iter().filter(|e| e.is_dir) {
        let Ok(at) = st.name.parse::<u64>() else {
            continue;
        };
        let (mut rel, mut abs) = (String::new(), trash.join(&st.name));
        let mut is_dir = true;
        let meta = std::fs::read_to_string(trash.join(format!("{}.meta", st.name)))
            .ok()
            .and_then(|m| {
                let mut l = m.lines();
                Some((l.next()? == "dir", l.next()?.to_owned()))
            });
        if let Some((d, p)) = meta {
            is_dir = d;
            rel = p;
        } else {
            while let Ok(list) = fs.list(&abs) {
                let [one] = list.as_slice() else { break };
                rel = if rel.is_empty() {
                    one.name.clone()
                } else {
                    format!("{rel}/{}", one.name)
                };
                abs = abs.join(&one.name);
                if !one.is_dir {
                    is_dir = false;
                    break;
                }
            }
        }
        if rel.is_empty() {
            continue;
        }
        items.push(yantt_core_types::TrashItem {
            id: format!("{}/{rel}", st.name),
            path: rel,
            at,
            is_dir,
        });
    }
    items.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.path.cmp(&b.path)));
    items
}

fn move_dir(
    app: &AppState,
    host: &crate::indexer::IndexHost,
    root: &Path,
    from: &VaultPath,
    to: &VaultPath,
) -> Result<Reply, UiError> {
    let fs = RealFs;
    let index = host.index().ok_or_else(crate::index_cmds::busy)?;
    let g = |p: &VaultPath| {
        fs.guard(root, p)
            .map_err(|e| err(UiErrorKind::InvalidPath, e.to_string()))
    };
    let (from_abs, to_abs) = (g(from)?, g(to)?);
    if from == to || to.as_str().starts_with(&format!("{}/", from.as_str())) {
        return Err(err(
            UiErrorKind::InvalidPath,
            "a folder cannot move into itself",
        ));
    }
    if !from_abs.is_dir() {
        return Err(err(UiErrorKind::NotFound, from.as_str()));
    }
    if fs.exists(&to_abs) {
        return Err(err(
            UiErrorKind::Io,
            format!("{} already exists", to.as_str()),
        ));
    }
    let (mut files, mut dirs) = (Vec::new(), Vec::new());
    walk(&fs, &from_abs, "", &mut files, &mut dirs);
    fs.create_dir_all(&to_abs)
        .map_err(|e| io(to.as_str(), &e))?;
    for d in &dirs {
        // Empty subfolders move too.
        let _ = fs.create_dir_all(&g(&join(to, d)?)?);
    }
    let (mut moved, mut updated, mut skipped) = (0u32, 0u32, Vec::new());
    let mut events = Vec::new();
    for rel in &files {
        let (src, dst) = (join(from, rel)?, join(to, rel)?);
        if is_md(rel) {
            let req = Request::Move {
                from: src.clone(),
                to: dst,
                expect: None,
            };
            match crate::index_cmds::run_write(app, host, &index, req) {
                Ok(Response::Move {
                    updated: u,
                    skipped: s,
                    ..
                }) => {
                    moved += 1;
                    updated += u32::try_from(u.len()).unwrap_or(u32::MAX);
                    skipped.extend(
                        s.into_iter()
                            .map(|s| format!("{}: {}", s.path.as_str(), s.reason)),
                    );
                }
                Ok(_) => return Err(crate::index_cmds::unexpected()),
                Err(e) => skipped.push(format!("{}: {}", src.as_str(), e.message)),
            }
        } else {
            let (sa, da): (PathBuf, PathBuf) = (g(&src)?, g(&dst)?);
            match fs.rename(&sa, &da, true) {
                Ok(()) => {
                    moved += 1;
                    events.push(WatchEvent::Renamed { from: sa, to: da });
                }
                Err(e) => skipped.push(format!("{}: {e}", src.as_str())),
            }
        }
    }
    after(app, &events);
    // The old folder disappears once it is empty (deepest first); a leftover file keeps it.
    for d in dirs {
        let _ = std::fs::remove_dir(from_abs.join(&d));
    }
    let _ = std::fs::remove_dir(&from_abs);
    Ok(Reply::FolderMoved {
        from: from.clone(),
        to: to.clone(),
        moved,
        updated,
        skipped,
    })
}
