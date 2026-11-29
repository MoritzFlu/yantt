//! Storing pasted images under `assets/`.

use crate::error::VaultError;
use crate::fs::Fs;
use std::path::Path;
use yantt_core_types::VaultPath;

fn io_err(p: &Path, source: std::io::Error) -> VaultError {
    VaultError::Io {
        path: p.display().to_string(),
        source,
    }
}

fn sanitise(stem: &str) -> String {
    let mut out = String::new();
    for c in stem.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let t = out.trim_matches('-');
    if t.is_empty() {
        "image".to_owned()
    } else {
        t.to_owned()
    }
}

/// File name for a pasted image: `<note-stem>-<YYYYmmdd-HHMMSS>.png`.
///
/// The note stem is lowercased; characters outside `[a-z0-9]` become `-`,
/// repeats collapse, edges are trimmed, and an empty stem becomes `image`.
/// `now` is `(year, month, day, hour, minute, second)`.
pub fn pasted_image_name(note: &VaultPath, now: (i32, u32, u32, u32, u32, u32)) -> String {
    let file = note.file_name();
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
    let (y, mo, d, h, mi, s) = now;
    format!(
        "{}-{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}.png",
        sanitise(stem)
    )
}

/// Stores PNG bytes under `assets/`, adding `-2`, `-3`, ... before `.png` if
/// the name exists. Never overwrites. Returns the vault path.
pub fn store_image<F: Fs>(
    fs: &F,
    root: &Path,
    name: &str,
    png: &[u8],
) -> Result<VaultPath, VaultError> {
    let dir_rel = VaultPath::from_rel("assets")?;
    let dir = fs.guard(root, &dir_rel)?;
    fs.create_dir_all(&dir).map_err(|e| io_err(&dir, e))?;
    let base = name.strip_suffix(".png").unwrap_or(name);
    for n in 1u32.. {
        let file = if n == 1 {
            format!("{base}.png")
        } else {
            format!("{base}-{n}.png")
        };
        let rel = VaultPath::from_rel(&format!("assets/{file}"))?;
        let abs = fs.guard(root, &rel)?;
        if fs.create_new(&abs, png).map_err(|e| io_err(&abs, e))? {
            return Ok(rel);
        }
    }
    unreachable!("u32 range exhausted")
}

/// File extensions that count as images when dropped.
pub const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "avif"];

/// Whether a file name has an image extension.
#[must_use]
pub fn is_image_name(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, e)| IMAGE_EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Copies the image file `src` (streamed, never read whole) to `assets/<name>`, adding
/// `-2`, `-3`, ... if the name exists. Never overwrites. The name is the sanitised stem
/// plus the lower-cased extension.
///
/// # Errors
/// `src` cannot be read, or `assets/` cannot be written (a symlink leaving the vault included).
pub fn store_image_file<F: Fs>(fs: &F, root: &Path, src: &Path) -> Result<VaultPath, VaultError> {
    let file = src
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| io_err(src, std::io::Error::other("file name is not UTF-8")))?;
    let (stem, ext) = file.rsplit_once('.').unwrap_or((file, "png"));
    let base = sanitise(stem);
    let ext = ext.to_ascii_lowercase();
    let dir_rel = VaultPath::from_rel("assets")?;
    let dir = fs.guard(root, &dir_rel)?;
    fs.create_dir_all(&dir).map_err(|e| io_err(&dir, e))?;
    for n in 1u32.. {
        let name = if n == 1 {
            format!("{base}.{ext}")
        } else {
            format!("{base}-{n}.{ext}")
        };
        let rel = VaultPath::from_rel(&format!("assets/{name}"))?;
        let abs = fs.guard(root, &rel)?;
        // Reopen per attempt: a collision is detected by create_new before any byte is read.
        let mut f = std::fs::File::open(src).map_err(|e| io_err(src, e))?;
        if fs
            .create_new_from(&abs, &mut f)
            .map_err(|e| io_err(&abs, e))?
        {
            return Ok(rel);
        }
    }
    unreachable!("u32 range exhausted")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::VaultError;
    use crate::fs::{MemFs, RealFs};
    use yantt_core_types::PathError;

    const T: (i32, u32, u32, u32, u32, u32) = (2026, 3, 9, 4, 5, 6);

    #[test]
    fn names() {
        let p = |s| VaultPath::from_rel(s).unwrap();
        assert_eq!(
            pasted_image_name(&p("Meeting Notes/TSN Sync.md"), T),
            "tsn-sync-20260309-040506.png"
        );
        assert_eq!(
            pasted_image_name(&p("a/--__.md"), T),
            "image-20260309-040506.png"
        );
        assert_eq!(
            pasted_image_name(&p("x/Ä  b!!c.md"), T),
            "b-c-20260309-040506.png"
        );
    }

    #[test]
    fn collisions_never_overwrite() {
        let fs = MemFs::new();
        let root = Path::new("/v");
        fs.create_dir_all(root).unwrap();
        let a = store_image(&fs, root, "n-1.png", b"a").unwrap();
        let b = store_image(&fs, root, "n-1.png", b"b").unwrap();
        let c = store_image(&fs, root, "n-1.png", b"c").unwrap();
        assert_eq!(a.as_str(), "assets/n-1.png");
        assert_eq!(b.as_str(), "assets/n-1-2.png");
        assert_eq!(c.as_str(), "assets/n-1-3.png");
        let files = fs.files();
        assert_eq!(files[Path::new("/v/assets/n-1.png")], b"a");
        assert_eq!(files[Path::new("/v/assets/n-1-2.png")], b"b");
    }

    #[cfg(unix)]
    #[test]
    fn assets_symlink_escape_is_rejected() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("root");
        let outside = t.path().join("outside");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("assets")).unwrap();
        let r = store_image(&RealFs, &root, "x.png", b"p");
        assert!(matches!(r, Err(VaultError::Path(PathError::Escapes))));
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
    }

    #[test]
    fn dropped_files_are_streamed_into_assets_without_overwriting() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("v");
        std::fs::create_dir(&root).unwrap();
        let src = t.path().join("My Photo.JPG");
        std::fs::write(&src, b"jpegdata").unwrap();
        let a = store_image_file(&RealFs, &root, &src).unwrap();
        let b = store_image_file(&RealFs, &root, &src).unwrap();
        assert_eq!(a.as_str(), "assets/my-photo.jpg");
        assert_eq!(b.as_str(), "assets/my-photo-2.jpg");
        assert_eq!(
            std::fs::read(root.join("assets/my-photo-2.jpg")).unwrap(),
            b"jpegdata"
        );
        assert!(store_image_file(&RealFs, &root, &t.path().join("missing.png")).is_err());
        assert!(
            is_image_name("a.PNG")
                && is_image_name("b.webp")
                && !is_image_name("c.pdf")
                && !is_image_name("png")
        );
    }
}
