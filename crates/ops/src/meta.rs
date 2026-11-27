//! `set_meta`: a textual edit of one frontmatter key. Only the lines of that key are
//! replaced (or one key is inserted before the closing delimiter); every other byte
//! stays as it is.

use crate::OpsCtx;
use crate::edit::{commit, load_expect};
use crate::error::OpsError;
use serde::{Deserialize, Serialize};
use yantt_core_types::{ContentHash, VaultPath};
use yantt_index::frontmatter;
use yantt_vault::fs::Fs;

/// A frontmatter value: a string or a list of strings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MetaValue {
    /// A scalar.
    Str(String),
    /// A list of scalars.
    List(Vec<String>),
}

pub(crate) fn set_meta<F: Fs>(
    ctx: &OpsCtx<'_, F>,
    path: &VaultPath,
    expect: ContentHash,
    key: &str,
    value: Option<&MetaValue>,
) -> Result<crate::Response, OpsError> {
    let n = load_expect(ctx, path, expect)?;
    let new = set_meta_text(n.text(), n.eol(), key, value)?;
    commit(ctx, path, &n, &new)
}

fn valid_key(k: &str) -> bool {
    let mut c = k.chars();
    c.next()
        .is_some_and(|f| f.is_ascii_alphabetic() || f == '_')
        && c.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
}

fn plain_ok(s: &str, flow: bool) -> bool {
    let Some(first) = s.chars().next() else {
        return false;
    };
    if s.trim() != s || "-?:,[]{}#&*!|>'\"%@`".contains(first) {
        return false;
    }
    if s.contains(": ") || s.contains(" #") || s.ends_with(':') {
        return false;
    }
    if flow && s.contains([',', '[', ']', '{', '}']) {
        return false;
    }
    let lc = s.to_ascii_lowercase();
    if matches!(
        lc.as_str(),
        "true" | "false" | "null" | "yes" | "no" | "on" | "off" | "y" | "n" | "~"
    ) {
        return false;
    }
    if is_date(s) {
        return true;
    }
    let numeric = s.parse::<f64>().is_ok()
        || lc.starts_with("0x")
        || lc.starts_with("0o")
        || lc.starts_with(".inf")
        || lc.starts_with(".nan")
        || first.is_ascii_digit();
    !numeric
}

fn scalar(s: &str, flow: bool) -> Result<String, OpsError> {
    if s.chars().any(|c| c.is_control() && c != '\t') {
        return Err(OpsError::invalid(
            "multi-line or control characters are not supported in values",
        ));
    }
    if plain_ok(s, flow) && !s.contains('\t') {
        return Ok(s.to_owned());
    }
    let mut q = String::with_capacity(s.len() + 2);
    q.push('"');
    for c in s.chars() {
        match c {
            '"' => q.push_str("\\\""),
            '\\' => q.push_str("\\\\"),
            '\t' => q.push_str("\\t"),
            c => q.push(c),
        }
    }
    q.push('"');
    Ok(q)
}

/// Name of the top-level key a line starts, if it does.
fn top_key(line: &str) -> Option<String> {
    let l = line.trim_end_matches(['\n', '\r']);
    let first = l.chars().next()?;
    if matches!(first, ' ' | '\t' | '#' | '-' | '?') {
        return None;
    }
    if first == '"' || first == '\'' {
        let end = l[1..].find(first)? + 1;
        let rest = l[end + 1..].trim_start();
        return rest.starts_with(':').then(|| l[1..end].to_owned());
    }
    let i = l.find(':')?;
    let after = &l[i + 1..];
    (after.is_empty() || after.starts_with([' ', '\t'])).then(|| l[..i].trim_end().to_owned())
}

fn is_continuation(line: &str) -> bool {
    let l = line.trim_end_matches(['\n', '\r']);
    (l.starts_with([' ', '\t']) && !l.trim().is_empty()) || l == "-" || l.starts_with("- ")
}

/// Edits `text` (no BOM) so that top-level `key` has `value` (`None` removes it).
pub(crate) fn set_meta_text(
    text: &str,
    eol: &str,
    key: &str,
    value: Option<&MetaValue>,
) -> Result<String, OpsError> {
    if !valid_key(key) {
        return Err(OpsError::invalid(format!("bad key {key:?}")));
    }
    let fm = frontmatter::parse(text);
    if let Some(e) = &fm.error {
        return Err(OpsError::invalid(format!(
            "the frontmatter is not valid YAML: {e}"
        )));
    }
    let Some(range) = fm.range else {
        let Some(v) = value else {
            return Ok(text.to_owned());
        };
        let new = format!("---{eol}{}---{eol}{text}", render(key, v, false, 2, eol)?);
        return verify(new);
    };
    let block = &text[range.clone()];
    let lines: Vec<&str> = block.split_inclusive('\n').collect();
    if lines.len() < 2 {
        return Err(OpsError::invalid("cannot find the end of the frontmatter"));
    }
    let close = lines.len() - 1;
    let found = (1..close)
        .rev()
        .find(|&i| top_key(lines[i]).as_deref() == Some(key));
    let (start, end) = match found {
        Some(i) => {
            let mut end = i + 1;
            let mut j = i + 1;
            while j < close {
                if is_continuation(lines[j]) {
                    j += 1;
                    end = j;
                } else if lines[j].trim().is_empty() {
                    j += 1;
                } else {
                    break;
                }
            }
            (i, end)
        }
        None => (close, close),
    };
    let new_lines: String = match value {
        None => String::new(),
        Some(v) => {
            let (flow, indent) = found.map_or((false, 2), |_| style_of(&lines[start..end]));
            render(key, v, flow, indent, eol)?
        }
    };
    if value.is_none() && found.is_none() {
        return Ok(text.to_owned());
    }
    let mut out = String::with_capacity(text.len() + new_lines.len());
    out.push_str(&text[..range.start]);
    for l in &lines[..start] {
        out.push_str(l);
    }
    out.push_str(&new_lines);
    for l in &lines[end..] {
        out.push_str(l);
    }
    out.push_str(&text[range.end..]);
    verify(out)
}

/// Whether the existing key is written as a flow list and how far its block items
/// are indented.
fn style_of(key_lines: &[&str]) -> (bool, usize) {
    let first = key_lines.first().copied().unwrap_or("");
    let flow = first
        .split_once(':')
        .is_some_and(|(_, v)| v.trim_start().starts_with('['));
    let indent = key_lines
        .iter()
        .skip(1)
        .find(|l| l.trim_start().starts_with('-'))
        .map_or(2, |l| l.len() - l.trim_start().len());
    (flow, indent)
}

fn render(
    key: &str,
    v: &MetaValue,
    flow: bool,
    indent: usize,
    eol: &str,
) -> Result<String, OpsError> {
    Ok(match v {
        MetaValue::Str(s) => format!("{key}: {}{eol}", scalar(s, false)?),
        MetaValue::List(items) if items.is_empty() => format!("{key}: []{eol}"),
        MetaValue::List(items) if flow => {
            let parts: Result<Vec<_>, _> = items.iter().map(|i| scalar(i, true)).collect();
            format!("{key}: [{}]{eol}", parts?.join(", "))
        }
        MetaValue::List(items) => {
            let mut s = format!("{key}:{eol}");
            for i in items {
                s.push_str(&" ".repeat(indent));
                s.push_str("- ");
                s.push_str(&scalar(i, false)?);
                s.push_str(eol);
            }
            s
        }
    })
}

/// The edited text must still have valid frontmatter.
fn verify(new: String) -> Result<String, OpsError> {
    match frontmatter::parse(&new).error {
        Some(e) => Err(OpsError::invalid(format!(
            "the edit would make the frontmatter invalid: {e}"
        ))),
        None => Ok(new),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &str) -> Option<MetaValue> {
        Some(MetaValue::Str(v.to_owned()))
    }
    fn l(v: &[&str]) -> Option<MetaValue> {
        Some(MetaValue::List(v.iter().map(|x| (*x).to_owned()).collect()))
    }
    fn set(text: &str, key: &str, v: Option<MetaValue>) -> String {
        set_meta_text(text, "\n", key, v.as_ref()).unwrap()
    }

    #[test]
    fn replaces_only_the_key_line() {
        let t = "---\ntype: note  \ntopics: [a]\n# c\ncreated: 2026-01-01\n---\n# T\n";
        assert_eq!(
            set(t, "type", s("meeting")),
            "---\ntype: meeting\ntopics: [a]\n# c\ncreated: 2026-01-01\n---\n# T\n"
        );
    }

    #[test]
    fn inserts_before_closing_delimiter() {
        let t = "---\ntype: note\n---\nbody\n";
        assert_eq!(
            set(t, "status", s("open")),
            "---\ntype: note\nstatus: open\n---\nbody\n"
        );
        assert_eq!(set("---\n---\nx", "a", s("b")), "---\na: b\n---\nx");
    }

    #[test]
    fn creates_frontmatter() {
        assert_eq!(
            set("# T\n", "type", s("note")),
            "---\ntype: note\n---\n# T\n"
        );
        assert_eq!(set("", "a", l(&["x", "w"])), "---\na:\n  - x\n  - w\n---\n");
        assert_eq!(set("# T\n", "type", None), "# T\n");
    }

    #[test]
    fn block_list_replaced_with_its_continuation_lines() {
        let t = "---\ntopics:\n  - a\n  - b\ntype: note\n---\n";
        assert_eq!(
            set(t, "topics", l(&["c"])),
            "---\ntopics:\n  - c\ntype: note\n---\n"
        );
        assert_eq!(
            set(t, "topics", s("solo")),
            "---\ntopics: solo\ntype: note\n---\n"
        );
        assert_eq!(
            set(t, "topics", l(&[])),
            "---\ntopics: []\ntype: note\n---\n"
        );
        // Unindented sequence style is kept.
        let t = "---\ntopics:\n- a\n- b\ntype: note\n---\n";
        assert_eq!(
            set(t, "topics", l(&["x", "w", "z"])),
            "---\ntopics:\n- x\n- w\n- z\ntype: note\n---\n"
        );
        // Flow style is kept.
        let t = "---\ntopics: [a, b]\n---\n";
        assert_eq!(
            set(t, "topics", l(&["c", "d e"])),
            "---\ntopics: [c, d e]\n---\n"
        );
    }

    #[test]
    fn delete_removes_the_key_block_only() {
        let t = "---\na: 1\ntopics:\n  - a\n\n  - b\n\nb: 2\n---\nx\n";
        assert_eq!(set(t, "topics", None), "---\na: 1\n\nb: 2\n---\nx\n");
        assert_eq!(set(t, "nope", None), t);
    }

    #[test]
    fn multiline_scalar_is_replaced_whole() {
        let t = "---\nsummary: |\n  one\n  two\nother: x\n---\n";
        assert_eq!(
            set(t, "summary", s("short")),
            "---\nsummary: short\nother: x\n---\n"
        );
    }

    #[test]
    fn quoting() {
        let t = "---\na: x\n---\n";
        assert_eq!(set(t, "a", s("yes")), "---\na: \"yes\"\n---\n");
        assert_eq!(set(t, "a", s("12")), "---\na: \"12\"\n---\n");
        assert_eq!(set(t, "a", s("")), "---\na: \"\"\n---\n");
        assert_eq!(set(t, "a", s("k: v")), "---\na: \"k: v\"\n---\n");
        assert_eq!(
            set(t, "a", s("\"hi\" there")),
            "---\na: \"\\\"hi\\\" there\"\n---\n"
        );
        assert_eq!(set(t, "a", s("2026-05-01")), "---\na: 2026-05-01\n---\n");
        assert_eq!(set(t, "a", s("Größe")), "---\na: Größe\n---\n");
        assert!(set_meta_text(t, "\n", "a", s("l1\nl2").as_ref()).is_err());
        assert!(set_meta_text(t, "\n", "bad key", s("x").as_ref()).is_err());
    }

    #[test]
    fn crlf_and_duplicate_keys() {
        let t = "---\r\ntype: note\r\ntype: other\r\n---\r\nbody\r\n";
        assert_eq!(
            set_meta_text(t, "\r\n", "type", s("x").as_ref()).unwrap(),
            "---\r\ntype: note\r\ntype: x\r\n---\r\nbody\r\n"
        );
        assert_eq!(
            set_meta_text(t, "\r\n", "new", l(&["a"]).as_ref()).unwrap(),
            "---\r\ntype: note\r\ntype: other\r\nnew:\r\n  - a\r\n---\r\nbody\r\n"
        );
    }

    #[test]
    fn invalid_frontmatter_is_refused() {
        let t = "---\na: [unclosed\n---\nx\n";
        assert!(set_meta_text(t, "\n", "b", s("c").as_ref()).is_err());
    }
}
