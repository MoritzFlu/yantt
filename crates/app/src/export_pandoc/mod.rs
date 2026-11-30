//! Pandoc export of a note to `.tex`, `.pdf` or `.docx` in a vault folder, usually
//! the export subfolder (default `yantt/`) of an Overleaf repository.
//!
//! Exports only write files. They never run git: nothing is added, committed, pulled
//! or pushed; pushing to Overleaf stays the separate "Overleaf: Push" action
//! (invariant 25).
//!
//! The pandoc argument vector is built here and nowhere else (no shell):
//! `--from=markdown --standalone --output=<temp>/<name> --data-dir=<vault>/templates/export
//! --resource-path=.:<vault>` plus the format options and, for citations, `--biblatex`
//! (tex; a `references.bib` is written next to the `.tex`) or `--citeproc
//! --bibliography=<temp>/references.bib` (pdf, docx). `--shell-escape`,
//! `--pdf-engine-opt` and `--extract-media` are never passed. `-L` and `-d` are passed
//! only for the files the user lists in `[export]` (`lua_filters`, `defaults`), in the
//! joined `--lua-filter=PATH` / `--defaults=PATH` form so a value cannot be read as an
//! option. `templates/export/` (pandoc's data directory: templates, reference docs,
//! filters) is trusted code: do not put files there that you do not trust.
//!
//! Pandoc writes into a fresh temporary folder; only after it succeeded are the
//! results copied (atomically, through the vault path guard) into the target. The
//! files written for a note are listed in `<target>/.yantt-export.json`; a later
//! export of the same note removes files of its previous export that it no longer
//! produces (and only those, only if no other note's entry lists them, and only if the file
//! is a regular file inside the target whose content hash still equals the one recorded).
//! The notes folder itself cannot be a target (`VaultPath` is never empty).

use crate::state::{AppState, lock};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use yantt_config::m6::ExportConfig;
use yantt_core_types::{
    CoreEvent, ExportFormat, ExportTargets, Reply, UiError, UiErrorKind, VaultPath,
};
use yantt_runner::{JobEnd, JobSpec};
use yantt_vault::fs::{Fs, RealFs};
use yantt_vcs::{Kind, RepoMap};

/// Manifest file name inside a target folder.
pub const MANIFEST: &str = ".yantt-export.json";
const MAX_COPY: u64 = 50 * 1024 * 1024;

fn err(kind: UiErrorKind, message: impl Into<String>) -> UiError {
    UiError {
        kind,
        message: message.into(),
    }
}

fn root_of(app: &AppState) -> Result<PathBuf, UiError> {
    lock(&app.inner)
        .vault
        .as_ref()
        .map(|v| v.root().to_path_buf())
        .ok_or_else(|| err(UiErrorKind::NoVault, "no notes folder is open"))
}

/// Overleaf repositories and the configured export subfolder.
pub(crate) fn targets(app: &AppState) -> Result<Reply, UiError> {
    let root = root_of(app)?;
    let overleaf = RepoMap::load(&root, false)
        .map(|m| {
            m.repos()
                .iter()
                .filter(|r| r.kind == Kind::Overleaf)
                .map(yantt_vcs::RepoSpec::name)
                .collect()
        })
        .unwrap_or_default();
    let (subfolder, pandoc) = {
        let c = lock(&app.config);
        (
            c.config.export.subfolder.clone(),
            c.config.export.pandoc.clone(),
        )
    };
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    let pandoc_missing =
        (!yantt_runner::program_exists(&pandoc, &path_var, &root)).then_some(pandoc);
    Ok(Reply::ExportTargets {
        targets: ExportTargets {
            overleaf,
            subfolder,
            pandoc_missing,
        },
    })
}

/// Everything the argument vector depends on.
pub(crate) struct ArgvIn<'a> {
    pub cfg: &'a ExportConfig,
    pub format: ExportFormat,
    pub output: &'a Path,
    pub root: &'a Path,
    pub note: &'a Path,
    /// `--bibliography` file for citeproc (pdf, docx).
    pub bib: Option<&'a Path>,
    /// Use `--biblatex` (tex) instead of citeproc.
    pub biblatex: bool,
}

/// The pandoc command line. See the module docs for the rules.
pub(crate) fn build_argv(a: &ArgvIn<'_>) -> Vec<String> {
    let mut v = vec![
        a.cfg.pandoc.clone(),
        "--from=markdown".to_owned(),
        "--standalone".to_owned(),
        format!("--output={}", a.output.display()),
        format!("--data-dir={}", a.root.join("templates/export").display()),
        format!("--resource-path=.:{}", a.root.display()),
    ];
    match a.format {
        ExportFormat::Tex => v.push("--to=latex".to_owned()),
        ExportFormat::Docx => v.push("--to=docx".to_owned()),
        ExportFormat::Pdf => {}
    }
    if a.biblatex {
        v.push("--biblatex".to_owned());
    } else if let Some(b) = a.bib {
        v.push("--citeproc".to_owned());
        v.push(format!("--bibliography={}", b.display()));
    }
    if let Some(d) = a.cfg.defaults.as_deref().filter(|d| !d.is_empty()) {
        v.push(format!("--defaults={d}"));
    }
    for f in a.cfg.lua_filters.iter().filter(|f| !f.is_empty()) {
        v.push(format!("--lua-filter={f}"));
    }
    // An absolute path never starts with '-'.
    v.push(a.note.display().to_string());
    v
}

fn ext(f: ExportFormat) -> &'static str {
    match f {
        ExportFormat::Tex => "tex",
        ExportFormat::Pdf => "pdf",
        ExportFormat::Docx => "docx",
    }
}

/// Relative paths of the local images a note links (`![alt](path)`), as written,
/// without scheme, `..` or absolute paths. Duplicates are removed, order kept.
pub(crate) fn image_links(text: &str) -> Vec<String> {
    let re = regex::Regex::new(r"!\[[^\]]*\]\(\s*<?([^)\s>]+)").expect("valid regex");
    let mut out: Vec<String> = Vec::new();
    for c in re.captures_iter(text) {
        let l = c[1].replace("%20", " ");
        let bad = l.contains("://")
            || l.starts_with("data:")
            || l.starts_with('/')
            || l.starts_with('#')
            || l.split('/').any(|p| p == ".." || p.is_empty() || p == ".");
        if !bad && !out.contains(&l) {
            out.push(l);
        }
    }
    out
}

#[derive(Serialize, Deserialize, Default)]
struct Manifest {
    /// Note path to the files (relative to the target) written for it, each with the
    /// blake3 hash of the content written. Cleanup deletes a file only while it still
    /// has that hash.
    files: BTreeMap<String, BTreeMap<String, String>>,
}

/// One result file to place in the target.
struct Out {
    rel: String,
    bytes: Vec<u8>,
}

fn contains_git(p: &VaultPath) -> bool {
    p.as_str().split('/').any(|c| c == ".git")
}

/// Starts the export of `note` into `target_dir`.
pub(crate) fn export(
    app: &AppState,
    note: &VaultPath,
    format: ExportFormat,
    target_dir: &VaultPath,
) -> Result<Reply, UiError> {
    let root = root_of(app)?;
    if contains_git(target_dir) {
        return Err(err(
            UiErrorKind::InvalidPath,
            "exports never write into .git",
        ));
    }
    let note_abs = RealFs
        .guard(&root, note)
        .map_err(|e| err(UiErrorKind::InvalidPath, e.to_string()))?;
    let text = std::fs::read_to_string(&note_abs)
        .map_err(|e| err(UiErrorKind::NotFound, format!("{}: {e}", note.as_str())))?;
    RealFs
        .guard(&root, target_dir)
        .map_err(|e| err(UiErrorKind::InvalidPath, e.to_string()))?;
    let cfg = lock(&app.config).config.export.clone();
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    if !yantt_runner::program_exists(&cfg.pandoc, &path_var, &root) {
        return Err(err(
            UiErrorKind::Command,
            format!(
                "pandoc not found: {} (install it or set [export] pandoc)",
                cfg.pandoc
            ),
        ));
    }
    let tmp = tempfile::Builder::new()
        .prefix("yantt-export-")
        .tempdir()
        .map_err(|e| {
            err(
                UiErrorKind::Io,
                format!("cannot create a temporary folder: {e}"),
            )
        })?;
    // Citations: the entries of the keys the note uses.
    let mut warnings = Vec::new();
    let mut bib_text = None;
    if let Ok(keys) = crate::export_bib::scope_keys(app, note)
        && !keys.is_empty()
    {
        match crate::export_bib::render_bib(app, &keys) {
            Ok((t, missing)) if !t.trim().is_empty() => {
                if !missing.is_empty() {
                    warnings.push(format!("unknown citation keys: {}", missing.join(", ")));
                }
                bib_text = Some(t);
            }
            Ok((_, missing)) => {
                warnings.push(format!("unknown citation keys: {}", missing.join(", ")));
            }
            Err(e) => warnings.push(format!("citations not resolved: {}", e.message)),
        }
    }
    let bib_path = tmp.path().join("references.bib");
    if let Some(t) = &bib_text {
        std::fs::write(&bib_path, t).map_err(|e| {
            err(
                UiErrorKind::Io,
                format!("cannot write the bibliography: {e}"),
            )
        })?;
    }
    let stem = note
        .file_name()
        .rsplit_once('.')
        .map_or(note.file_name(), |(s, _)| s)
        .to_owned();
    let out_name = format!("{stem}.{}", ext(format));
    let output = tmp.path().join(&out_name);
    let tex = format == ExportFormat::Tex;
    let argv = build_argv(&ArgvIn {
        cfg: &cfg,
        format,
        output: &output,
        root: &root,
        note: &note_abs,
        bib: bib_text.as_ref().map(|_| bib_path.as_path()),
        biblatex: tex && bib_text.is_some(),
    });
    let note_dir = note_abs
        .parent()
        .map_or_else(|| root.clone(), Path::to_path_buf);
    let mut spec = JobSpec::new(
        "export",
        &format!("Export {out_name}"),
        argv,
        note_dir.clone(),
    );
    spec.timeout = Duration::from_secs(120);
    spec.env_remove = vec!["DISPLAY".into(), "WAYLAND_DISPLAY".into()];
    let images = if tex { image_links(&text) } else { Vec::new() };
    let emit = app.emitter();
    let (note2, target2, root2) = (note.clone(), target_dir.clone(), root.clone());
    let id = app
        .runner
        .submit(
            spec,
            Box::new(move |end| {
                let message = match end {
                    JobEnd::Finished(o) if o.status == Some(0) => {
                        let outs = collect_outputs(
                            &root2,
                            &note_dir,
                            &output,
                            &out_name,
                            tex.then_some(bib_text.as_deref()).flatten(),
                            &images,
                        );
                        match outs.and_then(|o| place(&root2, &note2, &target2, o)) {
                            Ok(n) => {
                                let mut m = format!(
                                    "Exported {out_name} to {} ({n} file{})",
                                    target2.as_str(),
                                    if n == 1 { "" } else { "s" }
                                );
                                for w in &warnings {
                                    m.push_str(&format!("; {w}"));
                                }
                                m
                            }
                            Err(e) => format!("Export {out_name} failed: {e}"),
                        }
                    }
                    JobEnd::Finished(o) => format!(
                        "Export {out_name} failed ({}):\n{}",
                        o.status
                            .map_or("killed or timed out".to_owned(), |s| format!(
                                "exit status {s}"
                            )),
                        last_lines(&o.output, 10)
                    ),
                    JobEnd::Cancelled => format!("Export {out_name} cancelled"),
                    JobEnd::StartFailed(e) => format!("Export {out_name}: {e}"),
                };
                drop(tmp);
                emit(CoreEvent::Toast { message });
            }),
        )
        .map_err(|e| err(UiErrorKind::Busy, e.to_string()))?;
    Ok(Reply::JobStarted { id })
}

fn last_lines(s: &str, n: usize) -> String {
    let v: Vec<&str> = s.trim().lines().rev().take(n).collect();
    v.into_iter().rev().collect::<Vec<_>>().join("\n")
}

/// The result file, `references.bib` (tex) and the linked images (tex).
fn collect_outputs(
    root: &Path,
    note_dir: &Path,
    output: &Path,
    out_name: &str,
    bib: Option<&str>,
    images: &[String],
) -> Result<Vec<Out>, String> {
    let bytes = std::fs::read(output).map_err(|_| format!("pandoc did not produce {out_name}"))?;
    let mut outs = vec![Out {
        rel: out_name.to_owned(),
        bytes,
    }];
    if let Some(b) = bib {
        outs.push(Out {
            rel: "references.bib".to_owned(),
            bytes: b.as_bytes().to_vec(),
        });
    }
    let canon_root = root.canonicalize().map_err(|e| e.to_string())?;
    for link in images {
        // Next to the note first, then from the vault root; never outside the vault.
        let found = [note_dir.join(link), root.join(link)]
            .into_iter()
            .filter_map(|p| p.canonicalize().ok())
            .find(|p| p.starts_with(&canon_root) && p.is_file());
        let Some(src) = found else { continue };
        if std::fs::metadata(&src).is_ok_and(|m| m.len() > MAX_COPY) {
            continue;
        }
        let bytes = std::fs::read(&src).map_err(|e| format!("{link}: {e}"))?;
        outs.push(Out {
            rel: link.clone(),
            bytes,
        });
    }
    Ok(outs)
}

/// True if `abs` is a regular file (not a symlink) inside `target_abs` whose current
/// content hash equals `hash`, the one recorded when the export wrote it.
fn owned_unchanged(target_abs: &Path, abs: &Path, hash: &str) -> bool {
    use std::os::unix::fs::OpenOptionsExt;
    let (Ok(canon_t), Some(parent)) = (target_abs.canonicalize(), abs.parent()) else {
        return false;
    };
    let Ok(canon_p) = parent.canonicalize() else {
        return false;
    };
    if !canon_p.starts_with(&canon_t) {
        return false;
    }
    if !std::fs::symlink_metadata(abs).is_ok_and(|m| m.is_file()) {
        return false;
    }
    let Ok(mut f) = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(abs)
    else {
        return false;
    };
    if !f
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= MAX_COPY)
    {
        return false;
    }
    let mut h = blake3::Hasher::new();
    std::io::copy(&mut f, &mut h).is_ok() && h.finalize().to_hex().as_str() == hash
}

/// Writes `outs` into the target folder and updates the manifest. Returns the number
/// of files written.
fn place(
    root: &Path,
    note: &VaultPath,
    target: &VaultPath,
    outs: Vec<Out>,
) -> Result<usize, String> {
    let rel_in_target = |rel: &str| -> Result<(VaultPath, PathBuf), String> {
        let vp = if target.as_str().is_empty() {
            VaultPath::from_rel(rel)
        } else {
            VaultPath::from_rel(&format!("{}/{rel}", target.as_str()))
        }
        .map_err(|e| e.to_string())?;
        if contains_git(&vp) {
            return Err("exports never write into .git".to_owned());
        }
        let abs = RealFs.guard(root, &vp).map_err(|e| format!("{rel}: {e}"))?;
        Ok((vp, abs))
    };
    let (_, dir_abs) = rel_in_target(MANIFEST)
        .map(|(v, a)| (v, a.parent().map(Path::to_path_buf)))
        .and_then(|(v, d)| d.map(|d| (v, d)).ok_or_else(|| "bad target".to_owned()))?;
    RealFs.create_dir_all(&dir_abs).map_err(|e| e.to_string())?;
    let manifest_abs = dir_abs.join(MANIFEST);
    let mut manifest = std::fs::read(&manifest_abs)
        .ok()
        .and_then(|b| serde_json::from_slice::<Manifest>(&b).ok())
        .unwrap_or_default();
    let mut written: BTreeMap<String, String> = BTreeMap::new();
    for o in &outs {
        let (_, abs) = rel_in_target(&o.rel)?;
        if let Some(parent) = abs.parent() {
            RealFs.create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        RealFs
            .write_atomic(&abs, &o.bytes)
            .map_err(|e| format!("{}: {e}", o.rel))?;
        written.insert(o.rel.clone(), blake3::hash(&o.bytes).to_hex().to_string());
    }
    // Remove what the previous export of this note wrote and this one did not.
    let old = manifest.files.remove(note.as_str()).unwrap_or_default();
    for (rel, hash) in old {
        let still = written.contains_key(&rel);
        let shared = manifest.files.values().any(|v| v.contains_key(&rel));
        if still || shared {
            continue;
        }
        let Ok((_, abs)) = rel_in_target(&rel) else {
            continue;
        };
        if !owned_unchanged(&dir_abs, &abs, &hash) {
            continue;
        }
        let _ = std::fs::remove_file(&abs);
        // Drop folders that became empty, but never the target itself.
        let mut dir = abs.parent().map(Path::to_path_buf);
        while let Some(d) = dir {
            if d == dir_abs || std::fs::remove_dir(&d).is_err() {
                break;
            }
            dir = d.parent().map(Path::to_path_buf);
        }
    }
    let n = written.len();
    manifest.files.insert(note.as_str().to_owned(), written);
    let json = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    RealFs
        .write_atomic(&manifest_abs, &json)
        .map_err(|e| e.to_string())?;
    Ok(n)
}

#[cfg(test)]
mod tests;
