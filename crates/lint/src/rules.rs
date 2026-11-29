//! Regex rules of `[[lint.rule]]`, matched per line.

use crate::offsets::Utf16Map;
use regex::RegexBuilder;
use yantt_config::lint::LintRule;
use yantt_core_types::{DiagFix, DiagItem};

/// Applies `rules` to `text`. A rule whose pattern does not compile is skipped
/// (the config loader already warned).
#[must_use]
pub fn run(rules: &[LintRule], text: &str, map: &Utf16Map) -> Vec<DiagItem> {
    let mut out = Vec::new();
    for r in rules {
        let Ok(re) = RegexBuilder::new(&r.pattern)
            .case_insensitive(r.ignore_case)
            .size_limit(1 << 20)
            .build()
        else {
            continue;
        };
        let mut line_start = 0;
        for line in text.split('\n') {
            // A CR of a CRLF break is not part of the line.
            let body = line.strip_suffix('\r').unwrap_or(line);
            for caps in re.captures_iter(body) {
                let m = caps.get(0).expect("group 0");
                if m.is_empty() {
                    continue;
                }
                let (from, to) = (map.at(line_start + m.start()), map.at(line_start + m.end()));
                let fixes = r.replace.as_ref().map_or_else(Vec::new, |rep| {
                    let mut ins = String::new();
                    caps.expand(rep, &mut ins);
                    vec![DiagFix {
                        label: if ins.is_empty() {
                            "Remove".to_owned()
                        } else {
                            format!("Replace with \u{201c}{ins}\u{201d}")
                        },
                        from: from as u32,
                        to: to as u32,
                        insert: ins,
                    }]
                });
                out.push(DiagItem {
                    from: from as u32,
                    to: to as u32,
                    severity: r.severity.into(),
                    source: "rule".to_owned(),
                    rule: r.name.clone(),
                    message: r.message.clone(),
                    fixes,
                });
            }
            line_start += line.len() + 1;
        }
    }
    out
}
