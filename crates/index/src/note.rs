//! A parsed note: text, line index, frontmatter and the code ranges extractors skip.

use crate::frontmatter::{self, Frontmatter};
use std::ops::Range;
use yantt_core_types::VaultPath;

/// Everything an [`crate::extract::Extractor`] may look at.
#[derive(Debug)]
pub struct ParsedNote {
    /// Path of the note in the vault.
    pub path: VaultPath,
    /// Text without a leading BOM.
    pub text: String,
    /// Byte offset of each line start.
    pub line_starts: Vec<usize>,
    /// Parsed frontmatter.
    pub frontmatter: Frontmatter,
    /// Byte offset where the body starts (after the frontmatter block).
    pub body_start: usize,
    /// Sorted, non-overlapping byte ranges of fenced code blocks and inline code spans
    /// in the body. Indented code blocks are not recognised.
    pub code: Vec<Range<usize>>,
}

impl ParsedNote {
    /// Parses `raw` (a leading BOM is dropped).
    pub fn new(path: VaultPath, raw: &str) -> Self {
        let text = raw.strip_prefix('\u{feff}').unwrap_or(raw).to_owned();
        let frontmatter = frontmatter::parse(&text);
        let body_start = frontmatter.range.as_ref().map_or(0, |r| r.end);
        let mut line_starts = vec![0];
        line_starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
        if line_starts.last() == Some(&text.len()) && !text.is_empty() {
            line_starts.pop();
        }
        let code = code_ranges(&text, body_start);
        Self {
            path,
            text,
            line_starts,
            frontmatter,
            body_start,
            code,
        }
    }

    /// The text after the frontmatter.
    pub fn body(&self) -> &str {
        &self.text[self.body_start..]
    }

    /// Number of lines (a trailing newline does not start a new line).
    pub fn line_count(&self) -> u32 {
        if self.text.is_empty() {
            0
        } else {
            self.line_starts.len() as u32
        }
    }

    /// 1-based line of a byte offset.
    pub fn line_of(&self, offset: usize) -> u32 {
        self.line_starts.partition_point(|&s| s <= offset).max(1) as u32
    }

    /// Whether `offset` lies in a code block or code span.
    pub fn in_code(&self, offset: usize) -> bool {
        let i = self.code.partition_point(|r| r.end <= offset);
        self.code.get(i).is_some_and(|r| r.start <= offset)
    }

    /// Body lines as (start offset, content without `\n` / `\r\n`).
    pub fn body_lines(&self) -> impl Iterator<Item = (usize, &str)> {
        let t = &self.text;
        let mut pos = self.body_start;
        std::iter::from_fn(move || {
            if pos >= t.len() {
                return None;
            }
            let start = pos;
            let rest = &t[pos..];
            let (line, adv) = match rest.find('\n') {
                Some(i) => (&rest[..i], i + 1),
                None => (rest, rest.len()),
            };
            pos += adv;
            Some((start, line.strip_suffix('\r').unwrap_or(line)))
        })
    }
}

fn fence_open(line: &str) -> Option<(u8, usize)> {
    let t = line.trim_start_matches(' ');
    if line.len() - t.len() > 3 {
        return None;
    }
    let c = *t.as_bytes().first()?;
    if c != b'`' && c != b'~' {
        return None;
    }
    let n = t.bytes().take_while(|&b| b == c).count();
    if n < 3 || (c == b'`' && t[n..].contains('`')) {
        return None;
    }
    Some((c, n))
}

fn fence_closes(line: &str, c: u8, n: usize) -> bool {
    let t = line.trim_start_matches(' ');
    if line.len() - t.len() > 3 {
        return false;
    }
    let k = t.bytes().take_while(|&b| b == c).count();
    k >= n && t[k..].trim().is_empty()
}

/// Inline code spans of one line, as byte ranges relative to `base`.
fn inline_spans(line: &str, base: usize, out: &mut Vec<Range<usize>>) {
    let b = line.as_bytes();
    let run_at = |i: usize| b[i..].iter().take_while(|&&c| c == b'`').count();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'`' => {
                let n = run_at(i);
                let mut j = i + n;
                let mut close = None;
                while j < b.len() {
                    if b[j] == b'`' {
                        let m = run_at(j);
                        if m == n {
                            close = Some(j + m);
                            break;
                        }
                        j += m;
                    } else {
                        j += 1;
                    }
                }
                match close {
                    Some(e) => {
                        out.push(base + i..base + e);
                        i = e;
                    }
                    None => i += n,
                }
            }
            _ => i += 1,
        }
    }
}

fn code_ranges(text: &str, body_start: usize) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut open: Option<(u8, usize, usize)> = None;
    let mut pos = body_start;
    while pos < text.len() {
        let rest = &text[pos..];
        let (raw, adv) = match rest.find('\n') {
            Some(i) => (&rest[..i], i + 1),
            None => (rest, rest.len()),
        };
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        match open {
            Some((c, n, start)) => {
                if fence_closes(line, c, n) {
                    out.push(start..pos + adv);
                    open = None;
                }
            }
            None => match fence_open(line) {
                Some((c, n)) => open = Some((c, n, pos)),
                None => inline_spans(line, pos, &mut out),
            },
        }
        pos += adv;
    }
    if let Some((_, _, start)) = open {
        out.push(start..text.len());
    }
    out
}

#[cfg(test)]
pub(crate) fn note(text: &str) -> ParsedNote {
    ParsedNote::new(VaultPath::from_rel("dir/n.md").unwrap(), text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_and_offsets() {
        let n = note("a\nb\r\nc\n");
        assert_eq!(n.line_count(), 3);
        assert_eq!(n.line_of(0), 1);
        assert_eq!(n.line_of(2), 2);
        assert_eq!(n.line_of(6), 3);
        let v: Vec<_> = n.body_lines().collect();
        assert_eq!(v, [(0, "a"), (2, "b"), (5, "c")]);
        assert_eq!(note("").line_count(), 0);
        assert_eq!(note("x").line_count(), 1);
    }

    #[test]
    fn bom_and_frontmatter_offsets() {
        let n = note("\u{feff}---\ntitle: x\n---\nbody\n");
        assert!(!n.text.starts_with('\u{feff}'));
        assert_eq!(n.body(), "body\n");
        assert_eq!(n.line_of(n.body_start), 4);
    }

    #[test]
    fn code_ranges_table() {
        let t = "a `x` b\n```rs\n`y`\n```\n~~~\nz\n~~~~\nq ``a`b`` r `unclosed\n````\nopen";
        let n = note(t);
        let covered: Vec<&str> = n.code.iter().map(|r| &t[r.clone()]).collect();
        assert_eq!(
            covered,
            [
                "`x`",
                "```rs\n`y`\n```\n",
                "~~~\nz\n~~~~\n",
                "``a`b``",
                "````\nopen"
            ]
        );
        assert!(n.in_code(t.find("`y`").unwrap()));
        assert!(!n.in_code(t.find(" b").unwrap()));
    }

    #[test]
    fn backtick_fence_info_with_backtick_is_not_a_fence() {
        let n = note("``` a`b\ntext\n");
        assert!(n.code.iter().all(|r| !n.text[r.clone()].contains("text")));
    }

    #[test]
    fn fm_is_not_scanned_for_code() {
        let n = note("---\ntitle: `x\n---\n`a`");
        assert_eq!(n.code.len(), 1);
    }
}
