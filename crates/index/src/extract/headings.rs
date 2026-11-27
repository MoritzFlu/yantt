use super::{Extractor, NoteFacts};
use crate::note::ParsedNote;

/// A heading and the lines it covers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heading {
    /// 1-6.
    pub level: u8,
    /// Heading text as written (inline markup kept).
    pub text: String,
    /// Anchor: lowercase, spaces to `-`, punctuation removed. Not made unique.
    pub slug: String,
    /// 1-based first line.
    pub line: u32,
    /// 1-based last line: before the next heading of the same or a higher level,
    /// else the last line of the note.
    pub end_line: u32,
}

/// Lowercase, whitespace to `-`, everything except alphanumerics, `-` and `_` removed.
pub fn slugify(text: &str) -> String {
    let mut s = String::new();
    for c in text.trim().chars() {
        if c.is_whitespace() {
            s.push('-');
        } else if c.is_alphanumeric() || c == '-' || c == '_' {
            s.extend(c.to_lowercase());
        }
    }
    s
}

/// ATX and setext headings.
pub struct HeadingExtractor;

fn indent_ok(line: &str) -> Option<&str> {
    let t = line.trim_start_matches(' ');
    (line.len() - t.len() <= 3).then_some(t)
}

fn atx(line: &str) -> Option<(u8, String)> {
    let t = indent_ok(line)?;
    let n = t.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&n) {
        return None;
    }
    let rest = &t[n..];
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    let mut s = rest.trim();
    // Closing sequence: trailing #s preceded by whitespace (or the whole text).
    let stripped = s.trim_end_matches('#');
    if stripped.len() != s.len() && (stripped.is_empty() || stripped.ends_with([' ', '\t'])) {
        s = stripped.trim_end();
    }
    (!s.is_empty()).then(|| (n as u8, s.to_owned()))
}

fn setext_underline(line: &str) -> Option<u8> {
    let t = indent_ok(line)?.trim_end();
    let c = *t.as_bytes().first()?;
    if t.bytes().all(|b| b == c) {
        match c {
            b'=' => Some(1),
            b'-' => Some(2),
            _ => None,
        }
    } else {
        None
    }
}

fn can_be_setext_text(line: &str) -> bool {
    let Some(t) = indent_ok(line) else {
        return false;
    };
    if t.trim().is_empty() || atx(line).is_some() {
        return false;
    }
    let first = t.as_bytes()[0];
    if matches!(first, b'>' | b'|') || setext_underline(line).is_some() {
        return false;
    }
    let list = matches!(first, b'-' | b'*' | b'+') && t[1..].starts_with([' ', '\t']);
    let ordered = t
        .trim_start_matches(|c: char| c.is_ascii_digit())
        .starts_with(". ")
        && t.as_bytes()[0].is_ascii_digit();
    !(list || ordered)
}

impl Extractor for HeadingExtractor {
    fn id(&self) -> &'static str {
        "headings"
    }
    fn version(&self) -> u32 {
        1
    }
    fn extract(&self, note: &ParsedNote, out: &mut NoteFacts) {
        let mut found: Vec<Heading> = Vec::new();
        let mut prev: Option<(usize, &str)> = None;
        for (start, line) in note.body_lines() {
            if note.in_code(start) {
                prev = None;
                continue;
            }
            let ln = note.line_of(start);
            let mk = |level, text: String, line_no| Heading {
                level,
                slug: slugify(&text),
                text,
                line: line_no,
                end_line: 0,
            };
            if let Some((lvl, text)) = atx(line) {
                found.push(mk(lvl, text, ln));
                prev = None;
                continue;
            }
            if let (Some(lvl), Some((ps, pl))) = (setext_underline(line), prev)
                && can_be_setext_text(pl)
            {
                found.push(mk(lvl, pl.trim().to_owned(), note.line_of(ps)));
                prev = None;
                continue;
            }
            prev = Some((start, line));
        }
        let last = note.line_count();
        for i in 0..found.len() {
            let lvl = found[i].level;
            let end = found[i + 1..]
                .iter()
                .find(|h| h.level <= lvl)
                .map_or(last, |h| h.line.saturating_sub(1));
            found[i].end_line = end.max(found[i].line);
        }
        out.headings = found;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::note::note;

    fn hs(t: &str) -> Vec<Heading> {
        let mut f = NoteFacts::default();
        HeadingExtractor.extract(&note(t), &mut f);
        f.headings
    }
    fn brief(t: &str) -> Vec<(u8, String, String, u32, u32)> {
        hs(t)
            .into_iter()
            .map(|h| (h.level, h.text, h.slug, h.line, h.end_line))
            .collect()
    }

    #[test]
    fn atx_table() {
        let b = brief("# One\ntext\n## Two ##\n### Three\n## Four\nend\n");
        assert_eq!(
            b,
            [
                (1, "One".into(), "one".into(), 1, 6),
                (2, "Two".into(), "two".into(), 3, 4),
                (3, "Three".into(), "three".into(), 4, 4),
                (2, "Four".into(), "four".into(), 5, 6),
            ]
        );
    }

    #[test]
    fn atx_edge_cases() {
        assert!(hs("#nospace\n").is_empty());
        assert!(hs("####### seven\n").is_empty());
        assert!(hs("    # indented code\n").is_empty());
        assert_eq!(hs("   # three\n")[0].text, "three");
        assert_eq!(hs("# C#\n")[0].text, "C#");
        assert_eq!(hs("# a #b\n")[0].text, "a #b");
        assert!(hs("#\n").is_empty());
        assert_eq!(hs("#\ta\n")[0].text, "a");
    }

    #[test]
    fn setext() {
        let b = brief("Title\n=====\ntext\nSub\n---\nmore\n");
        assert_eq!(b[0], (1, "Title".into(), "title".into(), 1, 6));
        assert_eq!(b[1], (2, "Sub".into(), "sub".into(), 4, 6));
        // hr after a blank line, list item or table row is not a heading.
        assert!(hs("a\n\n---\nb\n").is_empty());
        assert!(hs("- item\n---\n").is_empty());
        assert!(hs("| a | b |\n---\n").is_empty());
        assert!(hs("---\n").is_empty());
    }

    #[test]
    fn code_is_skipped() {
        let t = "```\n# not\nTitle\n===\n```\n# yes\n    \n`# x`\n";
        let b = brief(t);
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].1, "yes");
    }

    #[test]
    fn frontmatter_is_skipped_and_lines_are_absolute() {
        let b = brief("---\ntitle: x\n# not\n---\n# Real\n");
        assert_eq!(b, [(1, "Real".into(), "real".into(), 5, 5)]);
    }

    #[test]
    fn unicode_slugs() {
        assert_eq!(slugify("Straße & Über — Ärger?"), "straße--über--ärger");
        assert_eq!(slugify("日本語 見出し"), "日本語-見出し");
        assert_eq!(slugify("Hello, World! v1.2"), "hello-world-v12");
        assert_eq!(slugify("a_b-c"), "a_b-c");
        assert_eq!(slugify("İstanbul").chars().count(), 9);
    }

    #[test]
    fn ranges_nest() {
        let b = brief("# A\n## B\n### C\n## D\n# E\n");
        let ends: Vec<u32> = b.iter().map(|h| h.4).collect();
        assert_eq!(ends, [4, 3, 3, 4, 5]);
    }

    #[test]
    fn crlf() {
        let b = brief("# A\r\ntext\r\n## B\r\n");
        assert_eq!(b[0].1, "A");
        assert_eq!(b[1].1, "B");
    }
}
