use super::{Extractor, NoteFacts};
use crate::note::ParsedNote;

/// A `- [ ]` / `- [x]` list item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    /// 1-based line.
    pub line: u32,
    /// Checked (`x` or `X`).
    pub done: bool,
    /// Text after the checkbox.
    pub text: String,
}

/// Task list items.
pub struct TaskExtractor;

fn parse(line: &str) -> Option<(bool, &str)> {
    let t = line.trim_start_matches([' ', '\t']);
    let t = t.strip_prefix(['-', '*', '+'])?;
    let t = t.strip_prefix([' ', '\t'])?.trim_start_matches([' ', '\t']);
    let t = t.strip_prefix('[')?;
    let (mark, rest) = (t.chars().next()?, &t[1..]);
    let done = match mark {
        ' ' => false,
        'x' | 'X' => true,
        _ => return None,
    };
    let rest = rest.strip_prefix(']')?;
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    Some((done, rest.trim()))
}

impl Extractor for TaskExtractor {
    fn id(&self) -> &'static str {
        "tasks"
    }
    fn version(&self) -> u32 {
        1
    }
    fn extract(&self, note: &ParsedNote, out: &mut NoteFacts) {
        for (start, line) in note.body_lines() {
            if note.in_code(start) {
                continue;
            }
            if let Some((done, text)) = parse(line) {
                out.tasks.push(Task {
                    line: note.line_of(start),
                    done,
                    text: text.to_owned(),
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
