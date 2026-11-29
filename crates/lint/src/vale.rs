//! Vale (`vale --output=JSON file`).
//!
//! Format (docs.vale.sh/topics/cli): an object keyed by file path whose values are
//! alert lists `{Action:{Name,Params}, Span:[start,end], Check, Message,
//! Severity, Match, Line, Suggestions}`. `Line` is 1-based; `Span` is a 1-based,
//! inclusive column range within that line. The docs do not pin the column unit
//! (characters or bytes), so the parser tries both and keeps the one whose slice of
//! the line equals `Match`; if neither does it searches `Match` in the line.

use crate::offsets::Utf16Map;
use crate::runner::{LintRunner, ProcSpec};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;
use yantt_config::lint::LintTool;
use yantt_core_types::{DiagFix, DiagItem, DiagSeverity};

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Alert {
    #[serde(default)]
    action: Option<Action>,
    #[serde(default)]
    suggestions: Vec<String>,
    #[serde(default)]
    span: Vec<usize>,
    #[serde(default)]
    check: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    severity: String,
    #[serde(default, rename = "Match")]
    matched: String,
    #[serde(default)]
    line: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Action {
    #[serde(default)]
    name: String,
    #[serde(default)]
    params: Option<Vec<String>>,
}

/// Parses Vale's JSON output for a document with the text `text`.
///
/// # Errors
/// The output is not Vale JSON.
pub fn parse(json: &str, text: &str, tool: &str) -> Result<Vec<DiagItem>, String> {
    let all: BTreeMap<String, Vec<Alert>> =
        serde_json::from_str(json).map_err(|e| format!("not Vale JSON: {e}"))?;
    let map = Utf16Map::new(text);
    // (byte start of line, line text without CR)
    let mut lines = Vec::new();
    let mut at = 0;
    for l in text.split('\n') {
        lines.push((at, l.strip_suffix('\r').unwrap_or(l)));
        at += l.len() + 1;
    }
    let mut out = Vec::new();
    for a in all.into_values().flatten() {
        let Some(&(start, line)) = a.line.checked_sub(1).and_then(|i| lines.get(i)) else {
            continue;
        };
        let Some((b0, b1)) = locate(line, &a.span, &a.matched) else {
            continue;
        };
        let (from, to) = (map.at(start + b0) as u32, map.at(start + b1) as u32);
        let mut fixes = Vec::new();
        let mut push = |label: String, insert: String| {
            if !fixes.iter().any(|f: &DiagFix| f.insert == insert) {
                fixes.push(DiagFix {
                    label,
                    from,
                    to,
                    insert,
                });
            }
        };
        match a.action.as_ref().map(|x| x.name.as_str()) {
            Some("remove") => push("Remove".into(), String::new()),
            Some("replace" | "edit") => {
                for p in a
                    .action
                    .as_ref()
                    .and_then(|x| x.params.as_ref())
                    .into_iter()
                    .flatten()
                {
                    push(format!("Replace with \u{201c}{p}\u{201d}"), p.clone());
                }
            }
            _ => {}
        }
        for s in &a.suggestions {
            push(format!("Replace with \u{201c}{s}\u{201d}"), s.clone());
        }
        out.push(DiagItem {
            from,
            to,
            severity: match a.severity.as_str() {
                "error" => DiagSeverity::Error,
                "warning" => DiagSeverity::Warning,
                _ => DiagSeverity::Info,
            },
            source: tool.to_owned(),
            rule: a.check,
            message: a.message,
            fixes,
        });
    }
    Ok(out)
}

/// Byte range inside `line` of an alert.
fn locate(line: &str, span: &[usize], matched: &str) -> Option<(usize, usize)> {
    if let [s, e] = *span
        && s >= 1
        && e >= s
    {
        // Columns as characters.
        let cs: Vec<(usize, char)> = line.char_indices().collect();
        if e <= cs.len() {
            let b0 = cs[s - 1].0;
            let b1 = cs.get(e).map_or(line.len(), |c| c.0);
            if line[b0..b1] == *matched {
                return Some((b0, b1));
            }
        }
        // Columns as bytes.
        if e <= line.len()
            && line.is_char_boundary(s - 1)
            && line.is_char_boundary(e)
            && line[s - 1..e] == *matched
        {
            return Some((s - 1, e));
        }
    }
    if matched.is_empty() {
        return None;
    }
    // Fallback: the Match text itself, nearest to the start column when it occurs often.
    let hint = span.first().copied().unwrap_or(1).saturating_sub(1);
    line.match_indices(matched)
        .min_by_key(|(b, _)| b.abs_diff(hint))
        .map(|(b, m)| (b, b + m.len()))
}

/// Runs `tool` (Vale) on the saved file `file`; `text` is the saved text.
///
/// # Errors
/// The program failed to start, timed out, or printed something that is not Vale JSON.
pub fn run(
    tool: &LintTool,
    runner: &dyn LintRunner,
    cwd: &Path,
    file: &Path,
    text: &str,
) -> Result<Vec<DiagItem>, String> {
    let spec = ProcSpec {
        program: tool.command.clone().unwrap_or_else(|| "vale".to_owned()),
        args: vec![
            "--output=JSON".into(),
            "--no-exit".into(),
            "--".into(),
            file.display().to_string(),
        ],
        cwd: cwd.to_path_buf(),
        timeout: Duration::from_secs(tool.timeout_s.max(1)),
        max_output: 16 << 20,
    };
    let o = runner
        .run(&spec)
        .map_err(|e| format!("cannot run {}: {e}", spec.program))?;
    if o.cancelled {
        return Err(format!("{} was cancelled", tool.name));
    }
    if o.timed_out {
        return Err(format!(
            "{} timed out after {} s",
            tool.name, tool.timeout_s
        ));
    }
    let out = String::from_utf8_lossy(&o.stdout);
    if out.trim().is_empty() {
        return if o.status == Some(0) {
            Ok(Vec::new())
        } else {
            Err(format!("{} failed: {}", tool.name, o.stderr.trim()))
        };
    }
    parse(&out, text, &tool.name)
}
