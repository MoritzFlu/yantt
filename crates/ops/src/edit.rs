//! Text edits: replace lines or the whole file, append to a section.

use crate::doc::{Loaded, normalize_eol};
use crate::error::OpsError;
use crate::read::find_heading;
use crate::{OpsCtx, Response, Writes};
use yantt_core_types::{ContentHash, VaultPath};
use yantt_vault::fs::Fs;

/// Writes `new_text` (BOM of the file kept) if it differs, as a CAS on `expect`.
pub(crate) fn commit<F: Fs>(
    ctx: &OpsCtx<'_, F>,
    path: &VaultPath,
    n: &Loaded,
    new_text: &str,
) -> Result<Response, OpsError> {
    let bytes = n.bytes_for(new_text);
    let hash = ContentHash::of(&bytes);
    if hash == n.hash {
        return Ok(Response::Written {
            path: path.clone(),
            hash,
            changed: false,
        });
    }
    crate::policy::check_frontmatter(ctx, path, Some(n.text()), new_text)?;
    let mut w = Writes::default();
    let r = w.write(ctx, path, Some(n.hash), &bytes);
    w.settle(ctx);
    Ok(Response::Written {
        path: path.clone(),
        hash: r?,
        changed: true,
    })
}

/// Loads the note and refuses early if its hash is not `expect`.
pub(crate) fn load_expect<F: Fs>(
    ctx: &OpsCtx<'_, F>,
    path: &VaultPath,
    expect: ContentHash,
) -> Result<Loaded, OpsError> {
    let n = ctx.load(path)?;
    if n.hash != expect {
        return Err(OpsError::Stale {
            current: Some(n.hash),
        });
    }
    Ok(n)
}

fn ends_with_newline(s: &str) -> bool {
    s.ends_with(['\n', '\r'])
}

pub(crate) fn replace<F: Fs>(
    ctx: &OpsCtx<'_, F>,
    path: &VaultPath,
    expect: ContentHash,
    from: Option<u32>,
    to: Option<u32>,
    text: &str,
) -> Result<Response, OpsError> {
    let n = load_expect(ctx, path, expect)?;
    let new = replace_text(&n, from.zip(to), from.is_some() != to.is_some(), text)?;
    commit(ctx, path, &n, &new)
}

fn replace_text(
    n: &Loaded,
    range: Option<(u32, u32)>,
    half: bool,
    text: &str,
) -> Result<String, OpsError> {
    if half {
        return Err(OpsError::invalid("from_line and to_line go together"));
    }
    let eol = n.eol();
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let new = normalize_eol(text, eol);
    let Some((from, to)) = range else {
        return Ok(new);
    };
    let count = n.line_count();
    if from == 0 || to < from {
        return Err(OpsError::invalid(format!("bad line range {from}-{to}")));
    }
    if to > count {
        return Err(OpsError::invalid(format!(
            "lines {from}-{to} are beyond the end ({count} lines)"
        )));
    }
    let (a, b) = (n.line_start(from), n.line_start(to + 1));
    let mut new = new;
    if ends_with_newline(&n.text()[a..b]) && !new.is_empty() && !new.ends_with(eol) {
        new.push_str(eol);
    }
    let t = n.text();
    Ok(format!("{}{new}{}", &t[..a], &t[b..]))
}

pub(crate) fn append_section<F: Fs>(
    ctx: &OpsCtx<'_, F>,
    path: &VaultPath,
    expect: ContentHash,
    heading: &str,
    text: &str,
) -> Result<Response, OpsError> {
    let n = load_expect(ctx, path, expect)?;
    let new = append_text(&n, heading, text)?;
    commit(ctx, path, &n, &new)
}

fn append_text(n: &Loaded, heading: &str, text: &str) -> Result<String, OpsError> {
    let eol = n.eol();
    let t = n.text();
    let heading = heading.trim();
    let hashes = heading.bytes().take_while(|&b| b == b'#').count();
    let name = if hashes > 0 && heading[hashes..].starts_with([' ', '\t']) {
        heading[hashes..].trim()
    } else {
        heading
    };
    if name.is_empty() || name.contains(['\n', '\r']) {
        return Err(OpsError::invalid("bad heading"));
    }
    if hashes > 6 {
        return Err(OpsError::invalid("heading level above 6"));
    }
    let mut ins = normalize_eol(text.strip_prefix('\u{feff}').unwrap_or(text), eol);
    if !ins.is_empty() && !ins.ends_with(eol) {
        ins.push_str(eol);
    }
    let Some(h) = find_heading(&n.facts.headings, heading) else {
        // New heading at the end of the file.
        let mut out = t.to_owned();
        if !out.is_empty() {
            if !ends_with_newline(&out) {
                out.push_str(eol);
            }
            let last_blank = out.lines().next_back().is_some_and(|l| l.trim().is_empty());
            if !last_blank {
                out.push_str(eol);
            }
        }
        let level = if hashes == 0 { 2 } else { hashes };
        out.push_str(&"#".repeat(level));
        out.push(' ');
        out.push_str(name);
        out.push_str(eol);
        if !ins.is_empty() {
            out.push_str(eol);
            out.push_str(&ins);
        }
        return Ok(out);
    };
    // Last non-blank line of the section.
    let mut last = h.line;
    for ln in h.line + 1..=h.end_line {
        let (a, b) = (n.line_start(ln), n.line_start(ln + 1));
        if !t[a..b].trim().is_empty() {
            last = ln;
        }
    }
    let pos = n.line_start(last + 1);
    let mut out = String::with_capacity(t.len() + ins.len() + 4);
    out.push_str(&t[..pos]);
    if pos > 0 && !ends_with_newline(&t[..pos]) {
        out.push_str(eol);
    }
    if last == h.line && !ins.is_empty() {
        out.push_str(eol);
    }
    out.push_str(&ins);
    out.push_str(&t[pos..]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use yantt_core_types::detect;

    fn load(text: &str) -> Loaded {
        let p = VaultPath::from_rel("n.md").unwrap();
        Loaded::from_text(
            &p,
            text.strip_prefix('\u{feff}').unwrap_or(text),
            detect(text.as_bytes()),
            ContentHash::of(text.as_bytes()),
        )
    }

    #[test]
    fn replace_lines_keeps_terminators_and_eol() {
        let n = load("a\nb\nc\n");
        assert_eq!(
            replace_text(&n, Some((2, 2)), false, "x").unwrap(),
            "a\nx\nc\n"
        );
        assert_eq!(
            replace_text(&n, Some((2, 3)), false, "x\ny\n").unwrap(),
            "a\nx\ny\n"
        );
        assert_eq!(replace_text(&n, Some((1, 2)), false, "").unwrap(), "c\n");
        let n = load("a\r\nb\r\nc");
        assert_eq!(
            replace_text(&n, Some((2, 2)), false, "x\ny").unwrap(),
            "a\r\nx\r\ny\r\nc"
        );
        assert_eq!(
            replace_text(&n, Some((3, 3)), false, "z").unwrap(),
            "a\r\nb\r\nz"
        );
        assert!(replace_text(&n, Some((3, 4)), false, "z").is_err());
        assert!(replace_text(&n, Some((0, 1)), false, "z").is_err());
        assert!(replace_text(&n, None, true, "z").is_err());
        assert_eq!(replace_text(&n, None, false, "q\n").unwrap(), "q\r\n");
    }

    #[test]
    fn append_into_existing_section() {
        let n = load("# T\n\n## A\none\n\n## B\ntwo\n");
        assert_eq!(
            append_text(&n, "A", "new").unwrap(),
            "# T\n\n## A\none\nnew\n\n## B\ntwo\n"
        );
        assert_eq!(
            append_text(&n, "b", "new\n").unwrap(),
            "# T\n\n## A\none\n\n## B\ntwo\nnew\n"
        );
    }

    #[test]
    fn append_includes_subsections_and_empty_sections() {
        let n = load("## A\n### A1\nx\n## B\n");
        assert_eq!(
            append_text(&n, "A", "n").unwrap(),
            "## A\n### A1\nx\nn\n## B\n"
        );
        assert_eq!(
            append_text(&n, "B", "n").unwrap(),
            "## A\n### A1\nx\n## B\n\nn\n"
        );
    }

    #[test]
    fn append_creates_missing_heading() {
        let n = load("# T\ntext");
        assert_eq!(
            append_text(&n, "New", "x").unwrap(),
            "# T\ntext\n\n## New\n\nx\n"
        );
        assert_eq!(
            append_text(&n, "### Deep", "x").unwrap(),
            "# T\ntext\n\n### Deep\n\nx\n"
        );
        let n = load("\u{feff}# T\r\n");
        assert_eq!(
            append_text(&n, "N", "a\nb").unwrap(),
            "# T\r\n\r\n## N\r\n\r\na\r\nb\r\n"
        );
        assert_eq!(append_text(&load(""), "N", "a").unwrap(), "## N\n\na\n");
    }

    #[test]
    fn append_to_last_line_without_newline() {
        let n = load("## A\nx");
        assert_eq!(append_text(&n, "A", "y").unwrap(), "## A\nx\ny\n");
    }
}
