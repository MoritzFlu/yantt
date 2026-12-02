//! "Strip YANTT metadata": removes what the app writes into notes from a folder's
//! notes, for repositories shared with people who use other editors. Only the app's
//! own keys go: the frontmatter keys `created`, `type` and `topics` (and a block that
//! is empty then), task block ids `^t-…` and the task fields `status`, `scheduled`,
//! `due` and `done`. Everything else stays byte for byte. A preview writes nothing;
//! each file is then written by compare and swap against its previewed hash.

use crate::OpsCtx;
use crate::doc::Loaded;
use crate::edit::{commit, load_expect};
use crate::error::OpsError;
use crate::meta::set_meta_text;
use std::collections::HashSet;
use yantt_core_types::{ContentHash, StripFile, StripKinds, StripLine, VaultPath};
use yantt_index::extract::TaskLine;
use yantt_index::frontmatter;
use yantt_vault::fs::Fs;

/// The frontmatter keys the app writes.
pub const FRONTMATTER_KEYS: [&str; 3] = ["created", "type", "topics"];
/// The inline task fields the app writes.
pub const TASK_FIELDS: [&str; 4] = ["status", "scheduled", "due", "done"];

/// `n`'s text without the metadata `kinds` names.
fn strip_text(n: &Loaded, kinds: StripKinds) -> Result<String, OpsError> {
    let eol = n.eol();
    let mut text = n.text().to_owned();
    if kinds.ids || kinds.fields {
        let tasks: HashSet<u32> = n.facts.tasks.iter().map(|t| t.line).collect();
        let mut out = String::with_capacity(text.len());
        for (i, line) in text.split_inclusive('\n').enumerate() {
            let no = u32::try_from(i + 1).unwrap_or(u32::MAX);
            let body = line.trim_end_matches(['\n', '\r']);
            let end = &line[body.len()..];
            if tasks.contains(&no)
                && let Some(mut t) = TaskLine::parse(body)
            {
                let before = t.clone();
                if kinds.ids && t.id.as_deref().is_some_and(|id| id.starts_with("t-")) {
                    t.id = None;
                }
                if kinds.fields {
                    t.fields.retain(|(k, _)| !TASK_FIELDS.contains(&k.as_str()));
                }
                if t != before {
                    out.push_str(&t.render());
                    out.push_str(end);
                    continue;
                }
            }
            out.push_str(line);
        }
        text = out;
    }
    if kinds.frontmatter {
        for k in FRONTMATTER_KEYS {
            text = set_meta_text(&text, eol, k, None)?;
        }
        let fm = frontmatter::parse(&text);
        if let Some(r) = fm.range {
            let inner_empty = text[r.clone()]
                .lines()
                .filter(|l| l.trim() != "---" && !l.trim().is_empty())
                .count()
                == 0;
            if inner_empty && fm.error.is_none() {
                let rest = &text[r.end..];
                // The blank line a template puts after the block goes with it.
                let rest = rest
                    .strip_prefix("\r\n")
                    .or_else(|| rest.strip_prefix('\n'))
                    .unwrap_or(rest);
                text = format!("{}{rest}", &text[..r.start]);
            }
        }
    }
    Ok(text)
}

/// The changed lines between `old` and `new` (line numbers of `old`).
fn diff_lines(old: &str, new: &str) -> Vec<StripLine> {
    let d = similar::TextDiff::from_lines(old, new);
    let mut out = Vec::new();
    let mut at = 0u32;
    for c in d.iter_all_changes() {
        let text = c.value().trim_end_matches(['\n', '\r']).to_owned();
        match c.tag() {
            similar::ChangeTag::Equal => {
                at += 1;
            }
            similar::ChangeTag::Delete => {
                at += 1;
                out.push(StripLine {
                    del: true,
                    line: at,
                    text,
                });
            }
            similar::ChangeTag::Insert => out.push(StripLine {
                del: false,
                line: at,
                text,
            }),
        }
    }
    out
}

fn in_scope(path: &str, scope: &str) -> bool {
    scope.is_empty() || path == scope || path.starts_with(&format!("{scope}/"))
}

pub(crate) fn preview<F: Fs>(
    ctx: &OpsCtx<'_, F>,
    scope: &str,
    kinds: StripKinds,
) -> Result<crate::Response, OpsError> {
    let scope = scope.trim_matches('/');
    let snap = ctx.index.snapshot();
    let mut paths: Vec<VaultPath> = snap
        .notes
        .iter()
        .filter(|n| in_scope(n.path.as_str(), scope))
        .map(|n| n.path.clone())
        .collect();
    paths.sort();
    let (mut files, mut skipped) = (Vec::new(), Vec::new());
    for p in paths {
        let n = match ctx.load(&p) {
            Ok(n) => n,
            Err(e) => {
                skipped.push(format!("{}: {e}", p.as_str()));
                continue;
            }
        };
        match strip_text(&n, kinds) {
            Ok(t) if t != n.text() => files.push(StripFile {
                lines: diff_lines(n.text(), &t),
                path: p,
                expect: n.hash,
            }),
            Ok(_) => {}
            Err(e) => skipped.push(format!("{}: {e}", p.as_str())),
        }
    }
    Ok(crate::Response::StripPreview { files, skipped })
}

pub(crate) fn strip_file<F: Fs>(
    ctx: &OpsCtx<'_, F>,
    path: &VaultPath,
    expect: ContentHash,
    kinds: StripKinds,
) -> Result<crate::Response, OpsError> {
    let n = load_expect(ctx, path, expect)?;
    let new = strip_text(&n, kinds)?;
    commit(ctx, path, &n, &new)
}
