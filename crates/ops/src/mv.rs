//! `move`: rename a note, then rewrite the links that point to it.
//!
//! The check of the target (exists, expected hash) and the rename are not atomic: a
//! writer that creates the target in between loses to `rename` with no-replace
//! semantics (reported as a conflict), but a change of the source after the hash
//! check is moved along unseen. Accepted: the caller's `expect` guards the common case.

use crate::doc::Loaded;
use crate::error::OpsError;
use crate::{Moved, OpsCtx, Response, Skipped, Writes};
use std::collections::HashSet;
use std::io::ErrorKind;
use yantt_core_types::{ContentHash, VaultPath};
use yantt_index::{IndexEvent, link_norm};
use yantt_vault::fs::Fs;

fn is_md(p: &VaultPath) -> bool {
    p.as_str().to_ascii_lowercase().ends_with(".md")
}

fn stem(p: &VaultPath) -> &str {
    let n = p.file_name();
    if is_md(p) { &n[..n.len() - 3] } else { n }
}

pub(crate) fn move_note<F: Fs>(
    ctx: &OpsCtx<'_, F>,
    from: &VaultPath,
    to: &VaultPath,
    expect: Option<ContentHash>,
) -> Result<Response, OpsError> {
    if from == to {
        return Err(OpsError::invalid("source and target are the same"));
    }
    if is_md(from) && !is_md(to) {
        return Err(OpsError::invalid("a note must keep the .md extension"));
    }
    let fs = ctx.vault.fs();
    let root = ctx.vault.root();
    let from_abs = fs.guard(root, from)?;
    let to_abs = fs.guard(root, to)?;
    let bytes = ctx.read_bytes(from)?;
    let current = ContentHash::of(&bytes);
    if let Some(e) = expect
        && e != current
    {
        return Err(OpsError::Stale {
            current: Some(current),
        });
    }
    if fs.exists(&to_abs) {
        return Err(OpsError::Conflict {
            msg: format!("{} exists", to.as_str()),
        });
    }
    // The index as it was before the move: backlinks and entry hashes come from it.
    let snap = ctx.index.snapshot();
    let io = |e: std::io::Error| OpsError::Io {
        msg: format!("{}: {e}", to.as_str()),
    };
    if let Some(dir) = to_abs.parent() {
        fs.create_dir_all(dir).map_err(io)?;
    }
    match fs.rename(&from_abs, &to_abs, true) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            return Err(OpsError::Conflict {
                msg: format!("{} exists", to.as_str()),
            });
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Err(OpsError::not_found(from.as_str()));
        }
        Err(e) => return Err(io(e)),
    }

    let mut updated: Vec<VaultPath> = Vec::new();
    let mut skipped: Vec<Skipped> = Vec::new();
    let mut w = Writes::default();
    if let Some(&moved_id) = snap.by_path.get(from) {
        let mut srcs: Vec<u32> = snap.backlinks[moved_id as usize]
            .iter()
            .map(|b| b.from)
            .collect();
        srcs.push(moved_id);
        srcs.sort_unstable();
        srcs.dedup();
        for id in srcs {
            let entry = &snap.notes[id as usize];
            let src_new = if id == moved_id { to } else { &entry.path };
            let res = (|| -> Result<Option<ContentHash>, String> {
                let bytes = ctx.read_bytes(src_new).map_err(|e| e.to_string())?;
                // The new text derives from these bytes, so they are what the write
                // must still find on disk. A note that changed since it was indexed is
                // still fixed up; only a concurrent change before our write skips it.
                let read_hash = ContentHash::of(&bytes);
                let n = OpsCtx::<F>::parse_bytes(&entry.path, &bytes).map_err(|e| e.to_string())?;
                let hits: Vec<bool> = snap.resolved[id as usize]
                    .iter()
                    .map(|r| r.target == Some(moved_id))
                    .collect();
                let Some(new_text) = fix_links(&n, &hits, src_new, from, to)? else {
                    return Ok(None);
                };
                match w.write(ctx, src_new, Some(read_hash), &n.bytes_for(&new_text)) {
                    Ok(h) => Ok(Some(h)),
                    Err(OpsError::Stale { .. }) => Err("changed on disk".into()),
                    Err(e) => Err(e.to_string()),
                }
            })();
            match res {
                Ok(Some(_)) => updated.push(src_new.clone()),
                Ok(None) => {}
                Err(reason) => skipped.push(Skipped {
                    path: src_new.clone(),
                    reason,
                }),
            }
        }
    }
    w.settle(ctx);
    let mut events = vec![IndexEvent::Renamed {
        from: from.clone(),
        to: to.clone(),
    }];
    events.extend(updated.iter().cloned().map(IndexEvent::Changed));
    ctx.index.apply(events);
    Ok(Response::Move {
        moved: Moved {
            from: from.clone(),
            to: to.clone(),
        },
        updated,
        skipped,
    })
}

/// A wiki-link found in the text.
struct WikiSpan {
    /// Byte range of the target (trimmed).
    start: usize,
    end: usize,
}

/// Finds the wiki-links of the body the way the index extractor does.
fn wiki_spans(n: &Loaded) -> Vec<WikiSpan> {
    let t = n.text();
    let b = t.as_bytes();
    let mut out = Vec::new();
    let mut i = n.note.body_start;
    while i < b.len() {
        if b[i] != b'[' || n.note.in_code(i) {
            i += 1;
            continue;
        }
        if b.get(i + 1) == Some(&b'[') {
            let rest = &t[i + 2..];
            let mut lim = rest.len().min(300);
            while !rest.is_char_boundary(lim) {
                lim -= 1;
            }
            if let Some(close) = rest[..lim].find("]]") {
                let inner = &rest[..close];
                let end = i + 2 + close + 2;
                if !inner.contains(['[', ']', '\n']) && !n.note.in_code(end - 1) {
                    let left = inner.split_once('|').map_or(inner, |(l, _)| l);
                    let target = left.split_once('#').map_or(left, |(l, _)| l);
                    let lead = target.len() - target.trim_start().len();
                    let start = i + 2 + lead;
                    out.push(WikiSpan {
                        start,
                        end: start + target.trim().len(),
                    });
                    i = end;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

/// New text of a wiki-link target that pointed at `old` after `old` became `new`.
fn new_wiki_target(target: &str, old: &VaultPath, new: &VaultPath) -> Option<String> {
    let has_md = target.to_ascii_lowercase().ends_with(".md");
    let base = if has_md {
        &target[..target.len() - 3]
    } else {
        target
    };
    let ext = if has_md { ".md" } else { "" };
    if base.contains('/') {
        let np = new.as_str();
        let np = np.strip_suffix(".md").unwrap_or(np);
        let r = format!("{np}{ext}");
        return (r != target).then_some(r);
    }
    if link_norm(base) != link_norm(stem(old)) || stem(new) == base {
        // A title is still valid; a stem that did not change needs nothing.
        return None;
    }
    Some(format!("{}{ext}", stem(new)))
}

/// Path of `target` relative to the folder `from_dir` (`""` for the root).
fn relative(from_dir: &str, target: &str) -> String {
    let dir: Vec<&str> = from_dir.split('/').filter(|s| !s.is_empty()).collect();
    let tgt: Vec<&str> = target.split('/').collect();
    let common = dir
        .iter()
        .zip(&tgt[..tgt.len() - 1])
        .take_while(|(a, b)| a == b)
        .count();
    let mut parts: Vec<&str> = vec![".."; dir.len() - common];
    parts.extend(&tgt[common..]);
    parts.join("/")
}

fn encode_path(p: &str, angle: bool) -> String {
    let mut s = String::with_capacity(p.len());
    for c in p.chars() {
        match c {
            '%' => s.push_str("%25"),
            ' ' if !angle => s.push_str("%20"),
            '(' if !angle => s.push_str("%28"),
            ')' if !angle => s.push_str("%29"),
            c => s.push(c),
        }
    }
    s
}

/// Byte range of the destination `url` of the link on `line`, and whether it is in
/// `<...>` form.
fn find_url(
    n: &Loaded,
    line: u32,
    url: &str,
    used: &mut HashSet<usize>,
) -> Option<(usize, usize, bool)> {
    let t = n.text();
    let mut at = n.line_start(line);
    while let Some(off) = t[at..].find("](") {
        let p = at + off;
        at = p + 2;
        if n.note.in_code(p) {
            continue;
        }
        let mut q = p + 2;
        while t[q..].starts_with([' ', '\t']) {
            q += 1;
        }
        let angle = t[q..].starts_with('<');
        if angle {
            q += 1;
        }
        let e = q + url.len();
        if t[q..].starts_with(url)
            && t[e..].starts_with([')', ' ', '\t', '\n', '\r', '>', '"', '\''])
            && used.insert(q)
        {
            return Some((q, e, angle));
        }
    }
    None
}

/// Rewrites the links of the note `n` (parsed at its old path) that point at `old`,
/// and, if the note itself moves, its relative links. `wiki_hits[k]`: wiki-link `k`
/// resolved to the moved note. `None`: nothing to change.
fn fix_links(
    n: &Loaded,
    wiki_hits: &[bool],
    src_new: &VaultPath,
    old: &VaultPath,
    new: &VaultPath,
) -> Result<Option<String>, String> {
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let t = n.text();
    let spans = wiki_spans(n);
    if spans.len() != n.facts.wikilinks.len() {
        return Err("cannot locate its wiki-links".into());
    }
    for (k, (sp, w)) in spans.iter().zip(&n.facts.wikilinks).enumerate() {
        if t[sp.start..sp.end] != w.target {
            return Err("cannot locate its wiki-links".into());
        }
        if wiki_hits.get(k) == Some(&true)
            && !w.target.is_empty()
            && let Some(r) = new_wiki_target(&w.target, old, new)
        {
            edits.push((sp.start, sp.end, r));
        }
    }
    let src_old = &n.note.path;
    let dir_of = |p: &VaultPath| p.parent().map_or(String::new(), |d| d.as_str().to_owned());
    let dir_new = dir_of(src_new);
    let dir_changed = dir_of(src_old) != dir_new;
    let mut used = HashSet::new();
    for l in &n.facts.links {
        let Some(r) = &l.resolved else { continue };
        let r2 = if r == old { new } else { r };
        if r2 == r && !dir_changed {
            continue;
        }
        let Some((s, e, angle)) = find_url(n, l.line, &l.target, &mut used) else {
            return Err("cannot locate its links".into());
        };
        let (rest, frag) = match l.target.split_once('#') {
            Some((a, f)) => (a, Some(f)),
            None => (l.target.as_str(), None),
        };
        let (path_part, query) = match rest.split_once('?') {
            Some((a, q)) => (a, Some(q)),
            None => (rest, None),
        };
        let np = if path_part.starts_with('/') {
            format!("/{}", r2.as_str())
        } else {
            let rel = relative(&dir_new, r2.as_str());
            if path_part.starts_with("./") && !rel.starts_with("../") {
                format!("./{rel}")
            } else {
                rel
            }
        };
        let mut url = encode_path(&np, angle);
        if let Some(q) = query {
            url.push('?');
            url.push_str(q);
        }
        if let Some(f) = frag {
            url.push('#');
            url.push_str(f);
        }
        if url != l.target {
            edits.push((s, e, url));
        }
    }
    if edits.is_empty() {
        return Ok(None);
    }
    edits.sort_by_key(|e| std::cmp::Reverse(e.0));
    let mut out = t.to_owned();
    for (s, e, r) in edits {
        out.replace_range(s..e, &r);
    }
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths() {
        assert_eq!(relative("", "a.md"), "a.md");
        assert_eq!(relative("x", "a.md"), "../a.md");
        assert_eq!(relative("x/y", "x/a.md"), "../a.md");
        assert_eq!(relative("x", "x/y/a.md"), "y/a.md");
        assert_eq!(relative("x/y", "z/a.md"), "../../z/a.md");
    }

    #[test]
    fn wiki_targets() {
        let p = |s: &str| VaultPath::from_rel(s).unwrap();
        let (o, n) = (p("a/old.md"), p("b/new.md"));
        assert_eq!(new_wiki_target("old", &o, &n).as_deref(), Some("new"));
        assert_eq!(new_wiki_target("OLD.md", &o, &n).as_deref(), Some("new.md"));
        assert_eq!(new_wiki_target("a/old", &o, &n).as_deref(), Some("b/new"));
        assert_eq!(new_wiki_target("Some Title", &o, &n), None);
        assert_eq!(new_wiki_target("old", &o, &p("b/old.md")), None);
    }
}
