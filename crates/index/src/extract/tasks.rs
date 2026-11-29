use super::{Extractor, NoteFacts};
use crate::note::ParsedNote;

/// A `- [ ]` / `- [x]` list item.
///
/// Inline fields (`[key:: value]`, Dataview syntax) and a block id (`^t-xxxxxx`) at
/// the end of the line are split off `text`; see [`TaskLine`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    /// 1-based line.
    pub line: u32,
    /// Checked (`x` or `X`).
    pub done: bool,
    /// Text after the checkbox, without fields and block id.
    pub text: String,
    /// Inline fields in file order.
    pub fields: Vec<(String, String)>,
    /// Block id without the `^`, e.g. `t-k3x7ab`.
    pub id: Option<String>,
    /// Columns of leading white space (a tab counts 4). Below 2 is a top-level item.
    pub indent: u32,
}

impl Task {
    /// The value of the first field called `key`.
    #[must_use]
    pub fn field(&self, key: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// Whether this is a top-level item (the unit the task tracker works with).
    #[must_use]
    pub fn top_level(&self) -> bool {
        self.indent < 2
    }
}

/// Task list items.
pub struct TaskExtractor;

/// One task line taken apart, so that an edit can change one part and write the rest
/// back as it was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskLine {
    /// Columns of leading white space.
    pub indent: u32,
    /// The line up to the start of the text, e.g. `  - [ ] `.
    pub prefix: String,
    /// Byte offset of the check mark inside `prefix`.
    pub mark_at: usize,
    /// Checked.
    pub done: bool,
    /// Text without fields and block id.
    pub text: String,
    /// Inline fields in file order.
    pub fields: Vec<(String, String)>,
    /// Block id without the `^`.
    pub id: Option<String>,
}

fn is_block_id(s: &str) -> bool {
    s.strip_prefix("t-")
        .is_some_and(|r| r.len() == 6 && r.bytes().all(|b| matches!(b, b'a'..=b'z' | b'2'..=b'7')))
}

fn is_field_key(k: &str) -> bool {
    k.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Splits trailing `[key:: value]` groups (and a block id after them) off `rest`.
/// Returns the remaining text, the fields in file order and the block id.
fn split_tail(rest: &str) -> (&str, Vec<(String, String)>, Option<String>) {
    let mut text = rest.trim_end();
    let mut id = None;
    if let Some(i) = text.rfind('^')
        && is_block_id(&text[i + 1..])
        && (i == 0 || text[..i].ends_with([' ', '\t']))
    {
        id = Some(text[i + 1..].to_owned());
        text = text[..i].trim_end();
    }
    let mut fields = Vec::new();
    while text.ends_with(']') {
        let Some(open) = text.rfind('[') else { break };
        let inner = &text[open + 1..text.len() - 1];
        let Some((k, v)) = inner.split_once("::") else {
            break;
        };
        if inner.contains(']') || !is_field_key(k.trim()) {
            break;
        }
        fields.push((k.trim().to_owned(), v.trim().to_owned()));
        text = text[..open].trim_end();
    }
    fields.reverse();
    (text, fields, id)
}

fn indent_cols(line: &str) -> u32 {
    line.chars()
        .take_while(|c| matches!(c, ' ' | '\t'))
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum()
}

impl TaskLine {
    /// Parses a list line (no line terminator) with a checkbox.
    #[must_use]
    pub fn parse(line: &str) -> Option<Self> {
        let t = line.trim_start_matches([' ', '\t']);
        let ws = line.len() - t.len();
        let after_marker = t.strip_prefix(['-', '*', '+'])?;
        let after_marker = after_marker.strip_prefix([' ', '\t'])?;
        let gap1 = after_marker.len() - after_marker.trim_start_matches([' ', '\t']).len();
        let box_ = after_marker
            .trim_start_matches([' ', '\t'])
            .strip_prefix('[')?;
        let mark = box_.chars().next()?;
        let done = match mark {
            ' ' => false,
            'x' | 'X' => true,
            _ => return None,
        };
        let rest = box_[mark.len_utf8()..].strip_prefix(']')?;
        if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
            return None;
        }
        let gap2 = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        // `- ` + gap + `[` + mark + `]` + gap2
        let mark_at = ws + 1 + 1 + gap1 + 1;
        let text_start = mark_at + 1 + 1 + gap2;
        let (text, fields, id) = split_tail(rest.trim_start_matches([' ', '\t']));
        Some(Self {
            indent: indent_cols(line),
            prefix: line[..text_start].to_owned(),
            mark_at,
            done,
            text: text.to_owned(),
            fields,
            id,
        })
    }

    /// The value of the first field called `key`.
    #[must_use]
    pub fn field(&self, key: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// Sets field `key` in place (appended if new); `None` removes it.
    pub fn set_field(&mut self, key: &str, value: Option<&str>) {
        let pos = self.fields.iter().position(|(k, _)| k == key);
        match (pos, value) {
            (Some(i), Some(v)) => v.clone_into(&mut self.fields[i].1),
            (Some(i), None) => {
                self.fields.remove(i);
            }
            (None, Some(v)) => self.fields.push((key.to_owned(), v.to_owned())),
            (None, None) => {}
        }
    }

    /// The line as it is written back.
    #[must_use]
    pub fn render(&self) -> String {
        let mut s = self.prefix.clone();
        s.replace_range(
            self.mark_at..=self.mark_at,
            if self.done { "x" } else { " " },
        );
        if self.text.is_empty() && self.fields.is_empty() && self.id.is_none() {
            return s.trim_end().to_owned();
        }
        if !s.ends_with([' ', '\t']) {
            s.push(' ');
        }
        s.push_str(&self.text);
        for (k, v) in &self.fields {
            if !s.ends_with([' ', '\t']) {
                s.push(' ');
            }
            s.push_str(&format!("[{k}:: {v}]"));
        }
        if let Some(id) = &self.id {
            if !s.ends_with([' ', '\t']) {
                s.push(' ');
            }
            s.push('^');
            s.push_str(id);
        }
        s
    }

    /// Text and fields in a canonical form, the identity of a task without a block id.
    #[must_use]
    pub fn identity(&self) -> String {
        identity(&self.text, &self.fields)
    }
}

/// The text hashed for [`Task`] identity: text, then the fields.
#[must_use]
pub fn identity(text: &str, fields: &[(String, String)]) -> String {
    let mut s = text.to_owned();
    for (k, v) in fields {
        s.push('\u{1f}');
        s.push_str(k);
        s.push('=');
        s.push_str(v);
    }
    s
}

impl Extractor for TaskExtractor {
    fn id(&self) -> &'static str {
        "tasks"
    }
    fn version(&self) -> u32 {
        2
    }
    fn extract(&self, note: &ParsedNote, out: &mut NoteFacts) {
        for (start, line) in note.body_lines() {
            if note.in_code(start) {
                continue;
            }
            if let Some(t) = TaskLine::parse(line) {
                out.tasks.push(Task {
                    line: note.line_of(start),
                    done: t.done,
                    text: t.text,
                    fields: t.fields,
                    id: t.id,
                    indent: t.indent,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::note::note;

    fn ts(t: &str) -> Vec<(u32, bool, String)> {
        let mut f = NoteFacts::default();
        TaskExtractor.extract(&note(t), &mut f);
        f.tasks
            .into_iter()
            .map(|t| (t.line, t.done, t.text))
            .collect()
    }

    fn tl(l: &str) -> TaskLine {
        TaskLine::parse(l).unwrap()
    }

    #[test]
    fn fields_and_block_id() {
        let t =
            tl("- [ ] Ask [[Max]] about [x] [due:: 2026-12-03] [status:: in-progress] ^t-k3x7ab");
        assert_eq!(t.text, "Ask [[Max]] about [x]");
        assert_eq!(
            t.fields,
            [
                ("due".into(), "2026-12-03".into()),
                ("status".into(), "in-progress".into())
            ]
        );
        assert_eq!(t.id.as_deref(), Some("t-k3x7ab"));
        assert_eq!(t.field("status"), Some("in-progress"));
        // Brackets in the text, or a wiki-link last, are not fields.
        assert_eq!(tl("- [ ] see [[a]]").fields, []);
        assert_eq!(tl("- [ ] a [b:: c] d").text, "a [b:: c] d");
        assert_eq!(tl("- [ ] x [1a:: v]").fields, []);
        assert_eq!(tl("- [ ] x ^t-ABCDEF").id, None);
        assert_eq!(tl("- [ ] x^t-abcdef").id, None);
        assert_eq!(tl("- [ ] ^t-abcdef").id.as_deref(), Some("t-abcdef"));
        // Unknown keys and empty values are kept.
        assert_eq!(tl("- [ ] x [k:: ]").fields, [("k".into(), String::new())]);
    }

    #[test]
    fn render_changes_only_what_was_set() {
        for l in [
            "- [ ] plain",
            "* [x]   spaced   text [due:: 2026-01-01] ^t-abcdef",
            "  + [ ] nested [k:: v]",
            "- [ ]",
        ] {
            assert_eq!(tl(l).render(), l.trim_end(), "{l}");
        }
        let mut t = tl("- [ ] a [status:: waiting] [x:: 1]");
        t.done = true;
        t.set_field("status", None);
        t.set_field("done", Some("2026-11-27"));
        t.id = Some("t-aaaaaa".into());
        assert_eq!(t.render(), "- [x] a [x:: 1] [done:: 2026-11-27] ^t-aaaaaa");
        t.set_field("x", Some("2"));
        assert_eq!(t.render(), "- [x] a [x:: 2] [done:: 2026-11-27] ^t-aaaaaa");
    }

    #[test]
    fn indent() {
        assert_eq!(tl("- [ ] a").indent, 0);
        assert_eq!(tl(" - [ ] a").indent, 1);
        assert_eq!(tl("  - [ ] a").indent, 2);
        assert_eq!(tl("\t- [ ] a").indent, 4);
    }

    #[test]
    fn table() {
        let t = "- [ ] open\n  * [x] nested done\n+ [X] caps\n- [] no\n- [y] no\n-[ ] no\n- [ ]no\n- [ ]\n[ ] bare\n1. [ ] ordered\n";
        assert_eq!(
            ts(t),
            [
                (1, false, "open".into()),
                (2, true, "nested done".into()),
                (3, true, "caps".into()),
                (8, false, "".into()),
            ]
        );
    }

    #[test]
    fn code_and_frontmatter_skipped() {
        assert_eq!(ts("```\n- [ ] x\n```\n- [ ] y\n"), [(4, false, "y".into())]);
        assert!(ts("---\nk: v\n---\n").is_empty());
        assert_eq!(
            ts("---\na: b\n---\n- [x] z ✓ ünï\n"),
            [(4, true, "z ✓ ünï".into())]
        );
    }
}
