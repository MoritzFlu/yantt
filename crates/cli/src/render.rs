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
pub fn render(r: &Response, numbers: bool) -> (String, bool) {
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
                let _ = writeln!(
                    o,
                    "{}-{}\t{}\t{}",
                    h.from_line,
                    h.to_line,
                    h.level,
                    field(&h.text)
                );
            }
        }
        Response::Get {
            hash,
            text,
            from_line,
            to_line,
        } => {
            let _ = writeln!(o, "hash\t{hash}\tlines\t{from_line}-{to_line}");
            if numbers {
                for (i, l) in text.split_inclusive('\n').enumerate() {
                    let _ = write!(o, "{}\t{l}", *from_line as usize + i);
                }
            } else {
                o.push_str(text);
            }
        }
        Response::Written { hash, .. } => {
            let _ = writeln!(o, "ok\t{hash}");
        }
        Response::StripPreview {
            files,
            skipped,
            kept,
        } => {
            empty = files.is_empty();
            for f in files {
                let _ = writeln!(o, "file\t{}\t{}", field(f.path.as_str()), f.expect);
                for l in &f.lines {
                    let sign = if l.del { '-' } else { '+' };
                    let _ = writeln!(o, "{sign}{}\t{}", l.line, field(&l.text));
                }
            }
            for s in skipped {
                let _ = writeln!(o, "skipped\t{}", field(s));
            }
            for s in kept {
                let _ = writeln!(o, "kept\t{}", field(s));
            }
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
        Response::TodoItems { items, .. } => {
            empty = items.is_empty();
            for i in items {
                let _ = writeln!(
                    o,
                    "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                    field(i.path.as_str()),
                    i.line,
                    i.id.as_deref().unwrap_or(""),
                    field(&i.group),
                    field(&i.status),
                    i.scheduled.as_deref().unwrap_or(""),
                    i.due.as_deref().unwrap_or(""),
                    i.file_hash,
                    field(&i.text)
                );
            }
        }
        Response::TodoGroups { groups, .. } => {
            for g in groups {
                let _ = writeln!(
                    o,
                    "{}\t{}\t{}\t{}\t{}\t{}",
                    field(&g.id),
                    field(&g.name),
                    g.open,
                    g.done,
                    g.color.as_deref().unwrap_or(""),
                    field(g.path.as_str())
                );
            }
        }
        Response::TodoDate { date, .. } => {
            let _ = writeln!(o, "{}", date.as_deref().unwrap_or(""));
        }
        Response::TodoWritten { write } => {
            let at = if write.line > 0 {
                format!("{}:{}", write.path.as_str(), write.line)
            } else {
                write.path.as_str().to_owned()
            };
            let _ = writeln!(
                o,
                "ok\t{}\t{}\t{}",
                field(&at),
                write.hash,
                write.id.as_deref().unwrap_or("")
            );
        }
        Response::Git { message, repos } => {
            if !message.is_empty() {
                let _ = writeln!(o, "{}", field(message));
            }
            for r in repos {
                let _ = writeln!(
                    o,
                    "repo\t{}\t{:?}\t{:?}\t{}\t+{}\t-{}{}",
                    field(if r.root.is_empty() { "." } else { &r.root }),
                    r.mode,
                    r.kind,
                    field(r.branch.as_deref().unwrap_or("-")),
                    r.ahead,
                    r.behind,
                    if r.merging { "\tmerging" } else { "" },
                );
                for f in &r.files {
                    let _ = writeln!(o, "{:?}\t{}", f.flag, field(&f.path));
                }
                for c in &r.conflicts {
                    let _ = writeln!(o, "conflict\t{}", field(c));
                }
            }
        }
    }
    (o, empty)
}
