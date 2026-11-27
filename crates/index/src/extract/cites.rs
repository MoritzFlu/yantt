use super::{Extractor, NoteFacts};
use crate::note::ParsedNote;

/// A pandoc citation key occurrence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cite {
    /// Key without the `@`.
    pub key: String,
    /// 1-based line.
    pub line: u32,
}

/// `@key` and `[@key, @k2]`.
pub struct CiteExtractor;

fn key_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "_:.#$%&+?<>~/-".contains(c)
}

/// Characters before `@` that make it part of an email, URL or word.
fn blocks_cite(prev: Option<char>) -> bool {
    prev.is_some_and(|p| p.is_alphanumeric() || matches!(p, '_' | '.' | '/' | ':' | '@' | '\\'))
}

impl Extractor for CiteExtractor {
    fn id(&self) -> &'static str {
        "cites"
    }
    fn version(&self) -> u32 {
        1
    }
    fn extract(&self, note: &ParsedNote, out: &mut NoteFacts) {
        let text = &note.text;
        for (at, _) in text[note.body_start..].match_indices('@') {
            let at = at + note.body_start;
            if note.in_code(at) || blocks_cite(text[..at].chars().next_back()) {
                continue;
            }
            let rest = &text[at + 1..];
            let first = rest.chars().next();
            if !first.is_some_and(|c| c.is_ascii_alphabetic() || c == '_') {
                continue;
            }
            let end = rest.find(|c| !key_char(c)).unwrap_or(rest.len());
            // Trailing punctuation is not part of the key.
            let key =
                rest[..end].trim_end_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
            if key.is_empty() {
                continue;
            }
            out.cites.push(Cite {
                key: key.to_owned(),
                line: note.line_of(at),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::note::note;

    fn cs(t: &str) -> Vec<(String, u32)> {
        let mut f = NoteFacts::default();
        CiteExtractor.extract(&note(t), &mut f);
        f.cites.into_iter().map(|c| (c.key, c.line)).collect()
    }
    fn keys(t: &str) -> Vec<String> {
        cs(t).into_iter().map(|c| c.0).collect()
    }

    #[test]
    fn forms() {
        assert_eq!(
            keys("see @smith2020 and [@doe:21, p. 3; @a_b.c/d]."),
            ["smith2020", "doe:21", "a_b.c/d"]
        );
        assert_eq!(keys("[-@x]"), ["x"]);
        assert_eq!(keys("@a, @b; (@c) @d."), ["a", "b", "c", "d"]);
        assert_eq!(keys("@key-with-dash and @k..."), ["key-with-dash", "k"]);
        assert_eq!(keys("@_priv"), ["_priv"]);
        assert_eq!(cs("x\n\n@k"), [("k".to_string(), 3)]);
    }

    #[test]
    fn not_cites() {
        assert!(keys("mail me: a@example.com or x.y@z.org").is_empty());
        assert!(keys("see https://medium.com/@user/post").is_empty());
        assert!(keys("@1abc @ @- @@x").is_empty());
        assert!(keys("`@code` and\n```\n@fenced\n```\n").is_empty());
        assert!(keys("---\nowner: @me\n---\n").is_empty());
        assert!(keys("ö@x").is_empty());
    }
}
