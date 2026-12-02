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
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;
use yantt_core_types::{ContentHash, StripFile, StripKinds, StripLine, VaultPath};
use yantt_index::IndexSnap;
use yantt_index::extract::TaskLine;
use yantt_index::frontmatter;
use yantt_vault::fs::Fs;

/// The frontmatter keys the app writes.
pub const FRONTMATTER_KEYS: [&str; 3] = ["created", "type", "topics"];
/// The inline task fields the app writes.
pub const TASK_FIELDS: [&str; 4] = ["status", "scheduled", "due", "done"];

/// Block ids (without `^`) that a wiki-link, embed or Markdown link points at, with
/// the notes that do. Ids are unique per vault, so the target is not resolved.
type Refs = HashMap<String, BTreeSet<String>>;

fn references(snap: &IndexSnap) -> Refs {
    let mut refs = Refs::new();
    for e in &snap.notes {
        let frags = e
            .wikilinks
            .iter()
            .filter_map(|w| w.heading.as_deref())
            .chain(e.links.iter().filter_map(|l| l.fragment.as_deref()));
        for f in frags {
            if let Some(id) = f.trim().strip_prefix("^t-") {
                refs.entry(format!("t-{id}"))
                    .or_default()
                    .insert(e.path.as_str().to_owned());
            }
        }
    }
    refs
}

/// Whether `c` separates the parts of a task line.
fn is_ws(c: Option<char>) -> bool {
    matches!(c, Some(' ' | '\t'))
}

/// The byte ranges of task line `body` that `kinds` removes, ascending: a `^t-` id
/// and the app's `[key:: value]` groups, each with one separating space where it
/// sat between two others (or at the end), so the rest of the line stays as written.
/// Follows the parsing rules of `TaskLine::parse`.
fn removals(body: &str, kinds: StripKinds, refs: &Refs) -> Vec<Range<usize>> {
    let Some(t) = TaskLine::parse(body) else {
        return Vec::new();
    };
    let start = t.prefix.len().min(body.len());
    let trim = |end: usize| start + body[start..end].trim_end().len();
    let mut found = Vec::new();
    let mut end = trim(body.len());
    if let Some(id) = &t.id {
        let i = end - id.len() - 1;
        if kinds.ids && id.starts_with("t-") && !refs.contains_key(id.as_str()) {
            found.push(i..end);
        }
        end = trim(i);
    }
    // Fields from the right, as `TaskLine::parse` takes them off.
    for (k, _) in t.fields.iter().rev() {
        let Some(open) = body[start..end].rfind('[').map(|o| start + o) else {
            break;
        };
        if kinds.fields && TASK_FIELDS.contains(&k.as_str()) {
            found.push(open..end);
        }
        end = trim(open);
    }
    found.reverse();
    for r in &mut found {
        let before = is_ws(body[..r.start].chars().next_back());
        let rest = &body[r.end..];
        let after = is_ws(rest.chars().next());
        if before && (after || rest.trim_end().is_empty()) {
            r.start -= 1;
        } else if !before && after {
            r.end += 1;
        }
    }
    found
}

/// `n`'s text without the metadata `kinds` names.
fn strip_text(n: &Loaded, kinds: StripKinds, refs: &Refs) -> Result<String, OpsError> {
    let eol = n.eol();
    let mut text = n.text().to_owned();
    if kinds.ids || kinds.fields {
        let tasks: HashSet<u32> = n.facts.tasks.iter().map(|t| t.line).collect();
        let mut out = String::with_capacity(text.len());
        for (i, line) in text.split_inclusive('\n').enumerate() {
            let no = u32::try_from(i + 1).unwrap_or(u32::MAX);
            let body = line.trim_end_matches(['\n', '\r']);
            let end = &line[body.len()..];
            if tasks.contains(&no) {
                let cut = removals(body, kinds, refs);
                if !cut.is_empty() {
                    let mut b = body.to_owned();
                    for r in cut.into_iter().rev() {
                        b.replace_range(r, "");
                    }
                    out.push_str(&b);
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
    let refs = references(&snap);
    let mut kept = Vec::new();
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
        if kinds.ids {
            for id in n.facts.tasks.iter().filter_map(|t| t.id.as_ref()) {
                if let Some(by) = refs.get(id) {
                    let by: Vec<&str> = by.iter().map(String::as_str).collect();
                    kept.push(format!(
                        "{}: ^{id} kept: referenced by {}",
                        p.as_str(),
                        by.join(", ")
                    ));
                }
            }
        }
        match strip_text(&n, kinds, &refs) {
            Ok(t) if t != n.text() => files.push(StripFile {
                lines: diff_lines(n.text(), &t),
                path: p,
                expect: n.hash,
            }),
            Ok(_) => {}
            Err(e) => skipped.push(format!("{}: {e}", p.as_str())),
        }
    }
    Ok(crate::Response::StripPreview {
        files,
        skipped,
        kept,
    })
}

pub(crate) fn strip_file<F: Fs>(
    ctx: &OpsCtx<'_, F>,
    path: &VaultPath,
    expect: ContentHash,
    kinds: StripKinds,
) -> Result<crate::Response, OpsError> {
    let n = load_expect(ctx, path, expect)?;
    let new = strip_text(&n, kinds, &references(&ctx.index.snapshot()))?;
    commit(ctx, path, &n, &new)
}
