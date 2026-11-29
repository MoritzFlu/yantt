//! Files dropped on a note (D87): images are copied (streamed) into `assets/`, files
//! already in the vault are not copied, other files are only linked.

use crate::state::{AppState, lock};
use std::path::{Path, PathBuf};
use yantt_core_types::{Cmd, DropItem, DropKind, Reply, UiError, UiErrorKind, VaultPath};
use yantt_vault::assets::{is_image_name, store_image_file};
use yantt_vault::fs::RealFs;

/// Images larger than this need the user's confirmation.
pub const LARGE_BYTES: u64 = 20 * 1024 * 1024;
/// At most this many files per drop.
const MAX_FILES: usize = 50;

pub(crate) fn is_drop_cmd(cmd: &Cmd) -> bool {
    matches!(cmd, Cmd::DropFiles { .. })
}

pub(crate) fn handle(app: &AppState, cmd: Cmd) -> Result<Reply, UiError> {
    let Cmd::DropFiles {
        paths, allow_large, ..
    } = cmd
    else {
        unreachable!("is_drop_cmd");
    };
    // The vault root only: copying a large file must not hold the state lock.
    let root = lock(&app.inner)
        .vault
        .as_ref()
        .map(|v| v.root().to_path_buf())
        .ok_or_else(|| err(UiErrorKind::NoVault, "no notes folder is open"))?;
    if paths.len() > MAX_FILES {
        return Err(err(
            UiErrorKind::Internal,
            format!("Too many files dropped at once (limit {MAX_FILES})"),
        ));
    }
    let items = paths
        .iter()
        .map(|p| one(&root, Path::new(p), allow_large))
        .collect();
    Ok(Reply::Dropped { items })
}

fn err(kind: UiErrorKind, message: impl Into<String>) -> UiError {
    UiError {
        kind,
        message: message.into(),
    }
}

fn failed(path: &Path, name: String, size: u64, why: impl Into<String>) -> DropItem {
    DropItem {
        kind: DropKind::Failed,
        name,
        abs: path.display().to_string(),
        path: None,
        size,
        error: Some(why.into()),
    }
}

fn one(root: &Path, src: &Path, allow_large: bool) -> DropItem {
    let name = src
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let canon: PathBuf = match src.canonicalize() {
        Ok(c) => c,
        Err(e) => return failed(src, name, 0, e.to_string()),
    };
    let meta = match std::fs::metadata(&canon) {
        Ok(m) if m.is_file() => m,
        Ok(_) => return failed(src, name, 0, "not a regular file"),
        Err(e) => return failed(src, name, 0, e.to_string()),
    };
    let size = meta.len();
    let abs = src.display().to_string();
    let item = |kind, path| DropItem {
        kind,
        name: name.clone(),
        abs: abs.clone(),
        path,
        size,
        error: None,
    };
    let image = is_image_name(&name);
    // Already in the vault: never copied.
    let root_canon = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    if let Ok(rel) = canon.strip_prefix(&root_canon)
        && let Some(vp) = rel.to_str().and_then(|r| VaultPath::from_rel(r).ok())
    {
        return item(
            if image {
                DropKind::Image
            } else {
                DropKind::Link
            },
            Some(vp),
        );
    }
    if !image {
        return item(DropKind::Link, None);
    }
    if size > LARGE_BYTES && !allow_large {
        return item(DropKind::Confirm, None);
    }
    match store_image_file(&RealFs, root, src) {
        Ok(vp) => item(DropKind::Image, Some(vp)),
        Err(e) => failed(src, name, size, e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let vault = t.path().join("vault");
        let out = t.path().join("outside");
        std::fs::create_dir(&vault).unwrap();
        std::fs::create_dir(&out).unwrap();
        (t, vault, out)
    }

    #[test]
    fn outside_image_is_copied_in_vault_file_is_not_other_files_are_links() {
        let (_t, vault, out) = setup();
        std::fs::write(out.join("Cat.PNG"), b"png").unwrap();
        std::fs::write(out.join("paper.pdf"), b"pdf").unwrap();
        std::fs::create_dir(vault.join("img")).unwrap();
        std::fs::write(vault.join("img/in.png"), b"x").unwrap();
        std::fs::write(vault.join("n.md"), b"x").unwrap();

        let r = one(&vault, &out.join("Cat.PNG"), false);
        assert_eq!(
            (r.kind, r.path.as_ref().map(VaultPath::as_str)),
            (DropKind::Image, Some("assets/cat.png"))
        );
        assert_eq!(std::fs::read(vault.join("assets/cat.png")).unwrap(), b"png");

        let r = one(&vault, &vault.join("img/in.png"), false);
        assert_eq!(
            (r.kind, r.path.as_ref().map(VaultPath::as_str)),
            (DropKind::Image, Some("img/in.png"))
        );
        assert!(!vault.join("assets/in.png").exists());

        let r = one(&vault, &out.join("paper.pdf"), false);
        assert_eq!((r.kind, r.path.is_none()), (DropKind::Link, true));
        assert!(!vault.join("assets/paper.pdf").exists());

        let r = one(&vault, &vault.join("n.md"), false);
        assert_eq!(
            (r.kind, r.path.as_ref().map(VaultPath::as_str)),
            (DropKind::Link, Some("n.md"))
        );
    }

    #[test]
    fn large_images_wait_for_confirmation() {
        let (_t, vault, out) = setup();
        let f = std::fs::File::create(out.join("big.png")).unwrap();
        f.set_len(LARGE_BYTES + 1).unwrap();
        let r = one(&vault, &out.join("big.png"), false);
        assert_eq!(r.kind, DropKind::Confirm);
        assert!(!vault.join("assets").exists());
        let r = one(&vault, &out.join("big.png"), true);
        assert_eq!(r.kind, DropKind::Image);
        assert_eq!(
            std::fs::metadata(vault.join("assets/big.png"))
                .unwrap()
                .len(),
            LARGE_BYTES + 1
        );
    }

    #[test]
    fn missing_files_and_directories_fail() {
        let (_t, vault, out) = setup();
        assert_eq!(
            one(&vault, &out.join("nope.png"), false).kind,
            DropKind::Failed
        );
        assert_eq!(one(&vault, &out, false).kind, DropKind::Failed);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_into_the_vault_is_judged_by_its_target() {
        let (_t, vault, out) = setup();
        std::fs::write(out.join("a.png"), b"x").unwrap();
        std::os::unix::fs::symlink(out.join("a.png"), vault.join("l.png")).unwrap();
        // The target is outside: it is copied, not referenced through the link.
        let r = one(&vault, &vault.join("l.png"), false);
        assert_eq!(r.path.as_ref().map(VaultPath::as_str), Some("assets/l.png"));
    }
}
