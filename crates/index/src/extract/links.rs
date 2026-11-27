use super::{Extractor, NoteFacts};
use crate::note::ParsedNote;
use yantt_core_types::VaultPath;

/// An inline Markdown link or image: `[text](url)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    /// Link text (alt text for images).
    pub text: String,
    /// Destination as written.
    pub target: String,
    /// `#fragment` of the destination, if any.
    pub fragment: Option<String>,
    /// For relative `.md` destinations: the vault path they point to.
    pub resolved: Option<VaultPath>,
    /// `![..](..)`.
    pub image: bool,
    /// 1-based line.
    pub line: u32,
}

/// A wiki-link `[[target#heading|alias]]` or embed `![[target]]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WikiLink {
    /// Target note name (may be empty for `[[#heading]]`).
    pub target: String,
    /// Part after `#`.
    pub heading: Option<String>,
    /// Part after `|`.
    pub alias: Option<String>,
    /// `![[..]]`.
    pub embed: bool,
    /// 1-based line.
    pub line: u32,
}

/// Inline links and images.
pub struct LinkExtractor;
/// Wiki-links.
pub struct WikiLinkExtractor;

/// How far to look for a closing bracket before giving up.
const MAX_SPAN: usize = 2000;

fn has_scheme(u: &str) -> bool {
    let Some(i) = u.find(':') else { return false };
    let s = &u[..i];
    s.len() > 1
        && s.starts_with(|c: char| c.is_ascii_alphabetic())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(h) = s.get(i + 1..i + 3)
            && let Ok(v) = u8::from_str_radix(h, 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Resolves a relative `.md` destination against the directory of `note`.
fn resolve(note: &VaultPath, path_part: &str) -> Option<VaultPath> {
    if path_part.is_empty() || has_scheme(path_part) || path_part.starts_with("//") {
        return None;
    }
    let decoded = percent_decode(path_part);
    if !decoded.to_ascii_lowercase().ends_with(".md") {
        return None;
    }
    let mut stack: Vec<String> = if decoded.starts_with('/') {
        Vec::new()
    } else {
        note.parent()
            .map(|p| p.as_str().split('/').map(str::to_owned).collect())
            .unwrap_or_default()
    };
    for seg in decoded.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                stack.pop()?;
            }
            s => stack.push(s.to_owned()),
        }
    }
    VaultPath::from_rel(&stack.join("/")).ok()
}

/// Finds the `]` matching the `[` at `open`, within one paragraph.
fn matching_bracket(t: &str, open: usize) -> Option<usize> {
    let b = t.as_bytes();
    let mut depth = 0usize;
    let mut i = open;
    let limit = (open + MAX_SPAN).min(b.len());
    while i < limit {
        match b[i] {
            b'\\' => i += 1,
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            b'\n' if b.get(i + 1) == Some(&b'\n') => return None,
            _ => {}
        }
        i += 1;
    }
    None
}

/// Parses `(url "title")` starting at `open` (a `(`); returns (url, end after `)`).
fn destination(t: &str, open: usize) -> Option<(&str, usize)> {
    let b = t.as_bytes();
    let limit = (open + MAX_SPAN).min(b.len());
    let mut i = open + 1;
    while i < limit && matches!(b[i], b' ' | b'\t') {
        i += 1;
    }
    let (url, mut j) = if b.get(i) == Some(&b'<') {
        let e = t[i + 1..limit].find(['>', '\n'])? + i + 1;
        if b[e] != b'>' {
            return None;
        }
        (&t[i + 1..e], e + 1)
    } else {
        let mut depth = 0usize;
        let mut j = i;
        while j < limit {
            match b[j] {
                b'\\' => j += 1,
                b'(' => depth += 1,
                b')' if depth == 0 => break,
                b')' => depth -= 1,
                b' ' | b'\t' | b'\n' => break,
                _ => {}
            }
            j += 1;
        }
        (&t[i..j.min(limit)], j)
    };
    while j < limit && matches!(b[j], b' ' | b'\t' | b'\n') {
        j += 1;
    }
    if b.get(j) == Some(&b'"') || b.get(j) == Some(&b'\'') {
        let q = b[j];
        let e = t[j + 1..limit].find(q as char)? + j + 1;
        j = e + 1;
        while j < limit && matches!(b[j], b' ' | b'\t' | b'\n') {
            j += 1;
        }
    }
    (b.get(j) == Some(&b')')).then_some((url, j + 1))
}

fn wikilink(t: &str, open: usize) -> Option<(&str, usize)> {
    let rest = &t[open + 2..];
    let limit = rest.len().min(300);
    let mut lim = limit;
    while !rest.is_char_boundary(lim) {
        lim -= 1;
    }
    let close = rest[..lim].find("]]")?;
    let inner = &rest[..close];
    if inner.contains(['[', ']', '\n']) {
        return None;
    }
    Some((inner, open + 2 + close + 2))
}

fn scan(note: &ParsedNote, out: &mut NoteFacts, want_links: bool, want_wiki: bool) {
    let t = &note.text;
    let b = t.as_bytes();
    let mut i = note.body_start;
    while i < b.len() {
        if b[i] != b'[' {
            i += 1;
            continue;
        }
        if note.in_code(i) {
            i += 1;
            continue;
        }
        let embed = i > 0 && b[i - 1] == b'!';
        if b.get(i + 1) == Some(&b'[') {
            if let Some((inner, end)) = wikilink(t, i)
                && !note.in_code(end - 1)
            {
                if want_wiki {
                    let (left, alias) = match inner.split_once('|') {
                        Some((l, a)) => (l, Some(a.trim().to_owned())),
                        None => (inner, None),
                    };
                    let (target, heading) = match left.split_once('#') {
                        Some((l, h)) => (l, Some(h.trim().to_owned())),
                        None => (left, None),
                    };
                    out.wikilinks.push(WikiLink {
                        target: target.trim().to_owned(),
                        heading,
                        alias,
                        embed,
                        line: note.line_of(i),
                    });
                }
                i = end;
                continue;
            }
            i += 1;
            continue;
        }
        let Some(close) = matching_bracket(t, i) else {
            i += 1;
            continue;
        };
        if b.get(close + 1) == Some(&b'(')
            && !note.in_code(close)
            && let Some((url, _end)) = destination(t, close + 1)
            && want_links
        {
            let (path_part, fragment) = match url.split_once('#') {
                Some((p, f)) => (p, Some(f.to_owned())),
                None => (url, None),
            };
            let path_part = path_part.split('?').next().unwrap_or("");
            out.links.push(Link {
                text: t[i + 1..close].to_owned(),
                target: url.to_owned(),
                fragment,
                resolved: resolve(&note.path, path_part),
                image: embed,
                line: note.line_of(i),
            });
        }
        // Link text may itself contain links or images; continue inside it.
        i += 1;
    }
}

impl Extractor for LinkExtractor {
    fn id(&self) -> &'static str {
        "links"
    }
    fn version(&self) -> u32 {
        1
    }
    fn extract(&self, note: &ParsedNote, out: &mut NoteFacts) {
        scan(note, out, true, false);
    }
}

impl Extractor for WikiLinkExtractor {
    fn id(&self) -> &'static str {
        "wikilinks"
    }
    fn version(&self) -> u32 {
        1
    }
    fn extract(&self, note: &ParsedNote, out: &mut NoteFacts) {
        scan(note, out, false, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::note::note;

    fn links(t: &str) -> Vec<Link> {
        let mut f = NoteFacts::default();
        LinkExtractor.extract(&note(t), &mut f);
        f.links
    }
    fn wikis(t: &str) -> Vec<WikiLink> {
        let mut f = NoteFacts::default();
        WikiLinkExtractor.extract(&note(t), &mut f);
        f.wikilinks
    }
    fn resolved(t: &str) -> Option<String> {
        links(t)[0].resolved.as_ref().map(|p| p.as_str().to_owned())
    }

    #[test]
    fn inline_links() {
        let l = links(
            "a [one](x.md) and [two](https://e.com/a_(b)) ![img](p.png \"t\")\n[three](<a b.md#h>)",
        );
        assert_eq!(l.len(), 4);
        assert_eq!(
            (l[0].text.as_str(), l[0].target.as_str(), l[0].line),
            ("one", "x.md", 1)
        );
        assert_eq!(l[1].target, "https://e.com/a_(b)");
        assert!(l[2].image && l[2].resolved.is_none());
        assert_eq!(l[3].target, "a b.md#h");
        assert_eq!(l[3].fragment.as_deref(), Some("h"));
        assert_eq!(l[3].line, 2);
    }

    #[test]
    fn resolution_against_note_dir() {
        // The test note lives at dir/n.md.
        assert_eq!(resolved("[a](x.md)").as_deref(), Some("dir/x.md"));
        assert_eq!(
            resolved("[a](./sub/x.md#h)").as_deref(),
            Some("dir/sub/x.md")
        );
        assert_eq!(resolved("[a](../top.md)").as_deref(), Some("top.md"));
        assert_eq!(resolved("[a](../../out.md)"), None);
        assert_eq!(resolved("[a](/root.md)").as_deref(), Some("root.md"));
        assert_eq!(resolved("[a](x%20y.md?q=1)").as_deref(), Some("dir/x y.md"));
        assert_eq!(resolved("[a](X.MD)").as_deref(), Some("dir/X.MD"));
        assert_eq!(resolved("[a](https://e.com/x.md)"), None);
        assert_eq!(resolved("[a](mailto:x@y.md)"), None);
        assert_eq!(resolved("[a](#frag)"), None);
        assert_eq!(resolved("[a](x.txt)"), None);
        assert_eq!(resolved("[a](%aé.md)").as_deref(), Some("dir/%aé.md"));
        assert_eq!(resolved("[a](x%.md)").as_deref(), Some("dir/x%.md"));
        assert_eq!(resolved("[a](Ünï.md)").as_deref(), Some("dir/Ünï.md"));
    }

    #[test]
    fn links_skip_code() {
        assert!(links("`[a](b.md)`\n```\n[c](d.md)\n```\n").is_empty());
        assert_eq!(links("`x` [a](b.md)").len(), 1);
    }

    #[test]
    fn not_links() {
        assert!(links("[a] (b.md)").is_empty());
        assert!(links("[a](b.md").is_empty());
        assert!(links("[a]\n\n(b.md)").is_empty());
        assert!(links("[unclosed (b.md)").is_empty());
        assert!(links(&"[".repeat(5000)).is_empty());
        assert!(links("[[wiki]]").is_empty());
    }

    #[test]
    fn nested_image_in_link() {
        let l = links("[![alt](i.png)](t.md)");
        assert_eq!(l.len(), 2);
        assert!(l.iter().any(|x| x.target == "t.md"));
        assert!(l.iter().any(|x| x.image));
    }

    #[test]
    fn wikilink_forms() {
        let w = wikis(
            "[[Note]] [[Note#Head]] [[Note|Alias]] [[Note#H|Al]] ![[emb]] [[#self]] [[ spaced | x ]]",
        );
        let v: Vec<_> = w
            .iter()
            .map(|w| {
                (
                    w.target.as_str(),
                    w.heading.as_deref(),
                    w.alias.as_deref(),
                    w.embed,
                )
            })
            .collect();
        assert_eq!(
            v,
            [
                ("Note", None, None, false),
                ("Note", Some("Head"), None, false),
                ("Note", None, Some("Alias"), false),
                ("Note", Some("H"), Some("Al"), false),
                ("emb", None, None, true),
                ("", Some("self"), None, false),
                ("spaced", None, Some("x"), false),
            ]
        );
    }

    #[test]
    fn wikilink_edge_cases() {
        assert!(wikis("`[[code]]`\n```\n[[fenced]]\n```").is_empty());
        assert!(wikis("[[unclosed").is_empty());
        assert!(wikis("[[a\nb]]").is_empty());
        assert!(wikis("---\nk: [[fm]]\n---\n").is_empty());
        assert_eq!(wikis("[[Ärger über Maß]]")[0].target, "Ärger über Maß");
        assert_eq!(wikis("x\n\n[[a]]")[0].line, 3);
        let long = format!("[[{}]]", "ä".repeat(400));
        assert!(wikis(&long).is_empty());
    }

    #[test]
    fn wikilinks_not_counted_as_links() {
        let mut f = NoteFacts::default();
        let n = note("[[a]](b.md) [x](y.md)");
        LinkExtractor.extract(&n, &mut f);
        WikiLinkExtractor.extract(&n, &mut f);
        assert_eq!(f.wikilinks.len(), 1);
        assert_eq!(f.links.len(), 1);
    }
}
