//! Read-only operations: search, outline, get, backlinks.

use crate::doc::{Loaded, normalize_eol};
use crate::error::OpsError;
use crate::{BacklinkInfo, HeadingInfo, HitInfo, LinkKind, OpsCtx, Response};
use yantt_core_types::VaultPath;
use yantt_index::Query;
use yantt_index::extract::{Heading, slugify};
use yantt_vault::fs::Fs;

pub(crate) fn search<F: Fs>(
    ctx: &OpsCtx<'_, F>,
    query: &str,
    limit: usize,
) -> Result<Response, OpsError> {
    let q = Query::parse(query).map_err(|e| OpsError::invalid(e.0))?;
    let snap = ctx.index.snapshot();
    let r = yantt_index::search(&snap, &q, limit);
    Ok(Response::Search {
        hits: r
            .hits
            .into_iter()
            .map(|h| HitInfo {
                path: h.path,
                title: h.title,
                type_: h.type_,
                topics: h.topics,
                line: h.line,
                snippet: h.snippet,
            })
            .collect(),
        total: r.total,
        partial: r.partial,
    })
}

pub(crate) fn outline<F: Fs>(ctx: &OpsCtx<'_, F>, path: &VaultPath) -> Result<Response, OpsError> {
    let n = ctx.load(path)?;
    Ok(Response::Outline {
        hash: n.hash,
        headings: n
            .facts
            .headings
            .iter()
            .map(|h| HeadingInfo {
                level: h.level,
                text: h.text.clone(),
                slug: h.slug.clone(),
                from_line: h.line,
                to_line: h.end_line,
            })
            .collect(),
    })
}

/// A parsed `get` target.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Whole(VaultPath),
    Heading(VaultPath, String),
    Lines(VaultPath, u32, u32),
}

pub(crate) fn parse_target(s: &str) -> Result<Target, OpsError> {
    if let Some((p, h)) = s.split_once('#') {
        if h.trim().is_empty() {
            return Err(OpsError::invalid("empty heading in target"));
        }
        return Ok(Target::Heading(
            VaultPath::from_rel(p)?,
            h.trim().to_owned(),
        ));
    }
    if let Some((p, r)) = s.rsplit_once(':') {
        let (a, b) = r.split_once('-').unwrap_or((r, r));
        if let (Ok(a), Ok(b)) = (a.parse::<u32>(), b.parse::<u32>()) {
            return Ok(Target::Lines(VaultPath::from_rel(p)?, a, b));
        }
    }
    Ok(Target::Whole(VaultPath::from_rel(s)?))
}

/// Finds a heading by text (case-insensitive) or slug. A leading `#`s prefix in the
/// query also has to match the level.
pub(crate) fn find_heading<'a>(headings: &'a [Heading], query: &str) -> Option<&'a Heading> {
    let q = query.trim();
    let hashes = q.bytes().take_while(|&b| b == b'#').count();
    let (level, q) = if hashes > 0 && q[hashes..].starts_with([' ', '\t']) {
        (Some(hashes), q[hashes..].trim())
    } else {
        (None, q)
    };
    let ok = |h: &&Heading| level.is_none_or(|l| usize::from(h.level) == l);
    let lc = q.to_lowercase();
    headings
        .iter()
        .filter(ok)
        .find(|h| h.text.to_lowercase() == lc)
        .or_else(|| {
            let slug = slugify(q);
            headings.iter().filter(ok).find(|h| h.slug == slug)
        })
}

pub(crate) fn get<F: Fs>(ctx: &OpsCtx<'_, F>, target: &str) -> Result<Response, OpsError> {
    let (path, from, to) = match parse_target(target)? {
        Target::Whole(p) => (p, None, None),
        Target::Heading(p, h) => {
            let n = ctx.load(&p)?;
            let hd = find_heading(&n.facts.headings, &h)
                .ok_or_else(|| OpsError::not_found(format!("{}#{h}", p.as_str())))?;
            return Ok(slice(&n, hd.line, hd.end_line));
        }
        Target::Lines(p, a, b) => (p, Some(a), Some(b)),
    };
    let n = ctx.load(&path)?;
    let count = n.line_count();
    match (from, to) {
        (Some(a), Some(b)) => {
            if a == 0 || b < a {
                return Err(OpsError::invalid(format!("bad line range {a}-{b}")));
            }
            if a > count {
                return Err(OpsError::invalid(format!(
                    "line {a} is beyond the end ({count} lines)"
                )));
            }
            Ok(slice(&n, a, b.min(count)))
        }
        _ => Ok(slice(&n, 1, count)),
    }
}

/// Lines `from..=to` (1-based, within the note; an empty note gives `1..=0`).
fn slice(n: &Loaded, from: u32, to: u32) -> Response {
    let (a, b) = if n.line_count() == 0 {
        (0, 0)
    } else {
        (n.line_start(from), n.line_start(to + 1))
    };
    Response::Get {
        hash: n.hash,
        text: normalize_eol(&n.text()[a..b], "\n"),
        from_line: from,
        to_line: to,
    }
}

pub(crate) fn backlinks<F: Fs>(
    ctx: &OpsCtx<'_, F>,
    path: &VaultPath,
) -> Result<Response, OpsError> {
    let snap = ctx.index.snapshot();
    let id = *snap
        .by_path
        .get(path)
        .ok_or_else(|| OpsError::not_found(path.as_str()))?;
    let mut v: Vec<BacklinkInfo> = snap.backlinks[id as usize]
        .iter()
        .map(|b| BacklinkInfo {
            path: snap.notes[b.from as usize].path.clone(),
            line: b.line,
            kind: if b.wiki {
                LinkKind::Wiki
            } else {
                LinkKind::Link
            },
            snippet: String::new(),
        })
        .collect();
    v.sort_by_key(|b| (b.path.clone(), b.line, b.kind == LinkKind::Link));
    let mut cache: Option<(VaultPath, Option<Loaded>)> = None;
    for b in &mut v {
        if cache.as_ref().is_none_or(|(p, _)| *p != b.path) {
            cache = Some((b.path.clone(), ctx.load(&b.path).ok()));
        }
        if let Some((_, Some(n))) = &cache {
            b.snippet = line_snippet(n, b.line);
        }
    }
    Ok(Response::Backlinks { backlinks: v })
}

/// The text of `line` (1-based), trimmed and cut to 120 characters.
fn line_snippet(n: &Loaded, line: u32) -> String {
    if line == 0 || line > n.line_count() {
        return String::new();
    }
    let t = n.text();
    let (a, b) = (n.line_start(line), n.line_start(line + 1));
    let l = t[a..b].trim();
    match l.char_indices().nth(120) {
        Some((i, _)) => format!("{}…", l[..i].trim_end()),
        None => l.to_owned(),
    }
}
