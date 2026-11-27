//! Text output of the responses.

use std::fmt::Write;
use yantt_ops::Response;

/// Replaces tabs and line breaks so a field stays on its line and in its column.
fn field(s: &str) -> String {
    s.chars()
        .map(|c| {
            if matches!(c, '\t' | '\n' | '\r') {
                ' '
            } else {
                c
            }
        })
        .collect()
}

/// TSV rendering of a response, and whether it counts as "no match" (exit 1).
pub fn render(r: &Response) -> (String, bool) {
    let mut o = String::new();
    let mut empty = false;
    match r {
        Response::Search { hits, total, .. } => {
            empty = hits.is_empty();
            for h in hits {
                let _ = writeln!(
                    o,
                    "{}\t{}\t{}\t{}\t{}\t{}",
                    field(h.path.as_str()),
                    h.line,
                    field(&h.title),
                    field(h.type_.as_deref().unwrap_or("")),
                    field(&h.topics.join(",")),
                    field(&h.snippet)
                );
            }
            if *total > hits.len() {
                let _ = writeln!(o, "+{} more", total - hits.len());
            }
        }
        Response::Outline { headings, .. } => {
            for h in headings {
                let _ = writeln!(o, "{}\t{}\t{}", h.from_line, h.level, field(&h.text));
            }
        }
        Response::Get {
            hash,
            text,
            from_line,
            to_line,
        } => {
            let _ = writeln!(o, "hash\t{hash}\tlines\t{from_line}-{to_line}");
            o.push_str(text);
        }
        Response::Written { hash, .. } => {
            let _ = writeln!(o, "ok\t{hash}");
        }
        Response::Move {
            moved,
            updated,
            skipped,
        } => {
            let _ = writeln!(o, "ok\t{}", field(moved.to.as_str()));
            for u in updated {
                let _ = writeln!(o, "updated\t{}", field(u.as_str()));
            }
            for s in skipped {
                let _ = writeln!(
                    o,
                    "skipped\t{}\t{}",
                    field(s.path.as_str()),
                    field(&s.reason)
                );
            }
        }
        Response::Backlinks { backlinks } => {
            empty = backlinks.is_empty();
            for b in backlinks {
                let kind = match b.kind {
                    yantt_ops::LinkKind::Wiki => "wiki",
                    yantt_ops::LinkKind::Link => "link",
                };
                let _ = writeln!(o, "{}\t{}\t{kind}", field(b.path.as_str()), b.line);
            }
        }
        Response::Capture { path, hash } => {
            let _ = writeln!(o, "ok\t{hash}\t{}", field(path.as_str()));
        }
        Response::Template { text, .. } => o.push_str(text),
    }
    (o, empty)
}
