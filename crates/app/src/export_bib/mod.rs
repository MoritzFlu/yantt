//! `.bib` export: the bibliography entries of the citation keys used by a note or a
//! folder.
//!
//! Keys come from the index (`@key`, `[@key]`). The entries come from Better BibTeX's
//! JSON-RPC `item.export` with the translator GUID of "Better BibLaTeX"
//! (`f895aa0d-f28e-47fe-b247-2ea77c6ed583`, from `translators/Better BibLaTeX.json` of
//! retorquere/zotero-better-bibtex; passing the GUID does not depend on the label).
//! Better BibTeX refuses a request with an unknown key, so the unknown keys are read
//! from its error, reported, and the export is repeated without them. If Zotero is not
//! reachable, the configured BibTeX auto-export file (`[zotero] export_path`) is
//! filtered by key instead. The file is written with a compare-and-swap on the old
//! content (`Vault::write_path`), never over a change made in between.
//!
//! Exports only write files; they never run git (invariant 25).

use crate::state::{AppState, lock};
use std::collections::BTreeSet;
use std::path::PathBuf;
use yantt_core_types::{
    BibExported, ChangeOrigin, ContentHash, OriginKind, Reply, UiError, UiErrorKind, VaultPath,
};
use yantt_vault::fs::Fs;
use yantt_vault::vault::WriteOutcome;
use yantt_zotero::{BETTER_BIBLATEX_GUID, Client, ZError, bib_blocks, missing_keys};

const MAX_ROUNDS: usize = 4;

fn err(kind: UiErrorKind, message: impl Into<String>) -> UiError {
    UiError {
        kind,
        message: message.into(),
    }
}

/// Citation keys used by `scope`: a note, or every note below a folder. Sorted, unique.
pub(crate) fn scope_keys(app: &AppState, scope: &VaultPath) -> Result<Vec<String>, UiError> {
    let index = app
        .index()
        .ok_or_else(|| err(UiErrorKind::Busy, "the index is still being built"))?;
    let snap = index.snapshot();
    let prefix = format!("{}/", scope.as_str());
    let mut keys = BTreeSet::new();
    for n in &snap.notes {
        let p = n.path.as_str();
        if p == scope.as_str() || p.starts_with(&prefix) {
            keys.extend(n.cites.iter().map(|c| c.key.clone()));
        }
    }
    Ok(keys.into_iter().collect())
}

/// Entries for `keys`: `(bib text, missing keys)`.
pub(crate) fn render_bib(
    app: &AppState,
    keys: &[String],
) -> Result<(String, Vec<String>), UiError> {
    let z = lock(&app.config).config.zotero.clone();
    let mut missing: BTreeSet<String> = BTreeSet::new();
    let mut live_err = None;
    if z.disabled.is_none() {
        let client = Client::new(&z.url);
        let mut want: Vec<String> = keys.to_vec();
        // Each round removes the keys Zotero reported as unknown. Whatever the last
        // round reports is returned as missing; the export file is never a silent
        // substitute for a reachable Zotero.
        for _ in 0..MAX_ROUNDS {
            if want.is_empty() {
                return Ok((String::new(), missing.into_iter().collect()));
            }
            match client.export(&want, BETTER_BIBLATEX_GUID) {
                Ok(text) => return Ok((text, missing.into_iter().collect())),
                Err(e @ ZError::Rpc { .. }) => {
                    let m = missing_keys(&e);
                    if m.is_empty() || !m.iter().any(|k| want.contains(k)) {
                        return Err(err(UiErrorKind::Io, e.to_string()));
                    }
                    want.retain(|k| !m.contains(k));
                    missing.extend(m);
                }
                Err(e) => {
                    live_err = Some(e);
                    break;
                }
            }
        }
        if live_err.is_none() {
            if want.is_empty() {
                return Ok((String::new(), missing.into_iter().collect()));
            }
            return Err(err(
                UiErrorKind::Io,
                "Zotero kept reporting unknown citation keys; try again",
            ));
        }
    }
    // Fallback: the BibTeX auto-export file.
    let Some(path) = z.export_path.as_deref().map(expand_home) else {
        let why = live_err.map_or_else(|| "Zotero is disabled".to_owned(), |e| e.to_string());
        return Err(err(
            UiErrorKind::Io,
            format!(
                "{why}. Start Zotero, or set [zotero] export_path to a Better BibTeX auto-export file"
            ),
        ));
    };
    let text =
        std::fs::read_to_string(&path).map_err(|e| err(UiErrorKind::Io, unreadable(&path, &e)))?;
    (app.emitter())(yantt_core_types::CoreEvent::Toast {
        message: format!(
            "Zotero is {}; the bibliography comes from {}",
            live_err.as_ref().map_or_else(
                || "disabled".to_owned(),
                |e| e.to_string().to_lowercase().replacen("zotero is ", "", 1)
            ),
            path.display()
        ),
    });
    let blocks = bib_blocks(&text);
    if blocks.is_empty() {
        return Err(err(
            UiErrorKind::Io,
            format!(
                "{} has no BibTeX entries (a CSL JSON export cannot be filtered into a .bib)",
                path.display()
            ),
        ));
    }
    let mut out = String::new();
    missing.clear();
    for k in keys {
        match blocks.iter().find(|(bk, _)| bk == k) {
            Some((_, raw)) => {
                out.push_str(raw);
                out.push_str("\n\n");
            }
            None => {
                missing.insert(k.clone());
            }
        }
    }
    Ok((out, missing.into_iter().collect()))
}

fn expand_home(p: &str) -> PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => dirs::home_dir().map_or_else(|| PathBuf::from(p), |h| h.join(rest)),
        None => PathBuf::from(p),
    }
}

/// Writes `bytes` to `target` (vault-relative): creates it, or replaces the content
/// that was read a moment ago. Returns the origin-annotated result.
pub(crate) fn write_target(
    app: &AppState,
    target: &VaultPath,
    bytes: &[u8],
    op: &str,
) -> Result<(), UiError> {
    let (root, outcome) = {
        let inner = lock(&app.inner);
        let v = inner
            .vault
            .as_ref()
            .ok_or_else(|| err(UiErrorKind::NoVault, "no notes folder is open"))?;
        let abs = v
            .fs()
            .guard(v.root(), target)
            .map_err(|e| err(UiErrorKind::InvalidPath, e.to_string()))?;
        let expect = match v.fs().read(&abs) {
            Ok(old) => Some(ContentHash::of(&old)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(err(UiErrorKind::Io, format!("{}: {e}", target.as_str()))),
        };
        let o = v
            .write_path(target, expect, bytes)
            .map_err(|e| err(UiErrorKind::Io, e.to_string()))?;
        (v.root().to_path_buf(), o)
    };
    match outcome {
        WriteOutcome::Written { .. } => {
            crate::origin::record_origin(
                app,
                &root,
                std::slice::from_ref(target),
                &ChangeOrigin {
                    kind: OriginKind::Local,
                    op: Some(op.to_owned()),
                    client: None,
                    at: crate::origin::now_ms(),
                },
            );
            Ok(())
        }
        WriteOutcome::Stale { .. } => Err(err(
            UiErrorKind::Io,
            format!(
                "{} changed while exporting; nothing was written",
                target.as_str()
            ),
        )),
    }
}

/// `ExportBib`.
pub(crate) fn export_bib(
    app: &AppState,
    scope: &VaultPath,
    target: &VaultPath,
) -> Result<Reply, UiError> {
    if !std::path::Path::new(target.as_str())
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("bib"))
    {
        return Err(err(
            UiErrorKind::InvalidPath,
            "the target must be a .bib file",
        ));
    }
    let keys = scope_keys(app, scope)?;
    if keys.is_empty() {
        return Err(err(
            UiErrorKind::NotFound,
            format!("{} cites nothing (no @key found)", scope.as_str()),
        ));
    }
    let (text, missing) = render_bib(app, &keys)?;
    let written = bib_blocks(&text).len();
    write_target(app, target, text.as_bytes(), "export bib")?;
    Ok(Reply::BibExported {
        result: BibExported {
            path: target.clone(),
            written: u32::try_from(written).unwrap_or(u32::MAX),
            missing,
        },
    })
}

#[cfg(test)]
mod tests;

/// "Cannot read <file>: <reason>" without the operating system's wording.
fn unreadable(path: &std::path::Path, e: &std::io::Error) -> String {
    let why = match e.kind() {
        std::io::ErrorKind::NotFound => "the file does not exist",
        std::io::ErrorKind::PermissionDenied => "no permission to read it",
        _ => "it cannot be read",
    };
    format!("Cannot read the BibTeX export {}: {why}", path.display())
}
