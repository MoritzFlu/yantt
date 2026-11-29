//! LanguageTool `/v2/check` client.
//!
//! Request: form `text`, `language` (POST, urlencoded). Response `matches[]` with
//! `offset`/`length` (Java `String` indices = UTF-16 code units), `message`,
//! `replacements[].value`, `rule{id,issueType}` and `context{text,offset,length}`.
//! The offsets are checked against `context` (emoji fixture): if they do not
//! select the same text as the context does, they are read as code points instead.

use crate::offsets::slice16;
use serde::Deserialize;
use std::time::Duration;
use yantt_config::is_loopback_url;
use yantt_config::lint::{DEFAULT_LT_URL, LintTool};
use yantt_core_types::{DiagFix, DiagItem, DiagSeverity};

#[derive(Deserialize)]
struct Response {
    #[serde(default)]
    matches: Vec<Match>,
}

#[derive(Deserialize)]
struct Match {
    message: String,
    offset: usize,
    length: usize,
    #[serde(default)]
    replacements: Vec<Repl>,
    rule: Rule,
    #[serde(default)]
    context: Option<Ctx>,
}

#[derive(Deserialize)]
struct Repl {
    value: String,
}

#[derive(Deserialize)]
struct Rule {
    id: String,
    #[serde(default, rename = "issueType")]
    issue_type: String,
}

#[derive(Deserialize)]
struct Ctx {
    text: String,
    offset: usize,
    length: usize,
}

/// Parses a `/v2/check` answer for `text` (the exact text that was sent).
///
/// # Errors
/// Not a LanguageTool answer.
pub fn parse(json: &str, text: &str, tool: &str) -> Result<Vec<DiagItem>, String> {
    let r: Response =
        serde_json::from_str(json).map_err(|e| format!("not LanguageTool JSON: {e}"))?;
    // Encode once; every match slices this vector (a long note with many matches must
    // not cost one full re-encoding per match).
    let units: Vec<u16> = text.encode_utf16().collect();
    let total = units.len();
    let cut = |f: usize, t: usize| {
        let t = t.min(total);
        String::from_utf16_lossy(&units[f.min(t)..t])
    };
    // UTF-16 offset of every code point index, built at most once, only if a match
    // needs the code-point reading.
    let mut cp_map: Option<Vec<usize>> = None;
    let mut out = Vec::new();
    for m in r.matches {
        let (mut from, mut len) = (m.offset, m.length);
        if let Some(c) = &m.context {
            let want = slice16(&c.text, c.offset, c.offset + c.length);
            if cut(from, from + len) != want {
                let map = cp_map.get_or_insert_with(|| {
                    let mut v = Vec::with_capacity(total + 1);
                    let mut u = 0;
                    for ch in text.chars() {
                        v.push(u);
                        u += ch.len_utf16();
                    }
                    v.push(u);
                    v
                });
                let at = |cp: usize| map.get(cp).copied().unwrap_or(total + 1);
                let (f, t) = (at(m.offset), at(m.offset + m.length));
                if f <= t && cut(f, t) == want {
                    (from, len) = (f, t - f);
                }
            }
        }
        if from + len > total || len == 0 {
            continue;
        }
        let to = from + len;
        let mut fixes: Vec<DiagFix> = Vec::new();
        for r in m.replacements.iter().take(8) {
            fixes.push(DiagFix {
                label: if r.value.is_empty() {
                    "Remove".to_owned()
                } else {
                    format!("Replace with \u{201c}{}\u{201d}", r.value)
                },
                from: from as u32,
                to: to as u32,
                insert: r.value.clone(),
            });
        }
        out.push(DiagItem {
            from: from as u32,
            to: to as u32,
            severity: match m.rule.issue_type.as_str() {
                "misspelling" => DiagSeverity::Error,
                "style" | "locale-violation" => DiagSeverity::Info,
                _ => DiagSeverity::Warning,
            },
            source: tool.to_owned(),
            rule: m.rule.id,
            message: m.message,
            fixes,
        });
    }
    Ok(out)
}

/// Replaces what is not prose by spaces of the same UTF-16 length: front matter,
/// fenced code, inline code, link targets, HTML tags and bare URLs.
#[must_use]
pub fn mask_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut fence, mut first) = (None::<String>, true);
    let mut in_front = false;
    for (i, raw) in text.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let cr = raw.len() != line.len();
        let t = line.trim_start();
        let blank = |l: &str| " ".repeat(l.encode_utf16().count());
        if first && line.trim_end() == "---" {
            in_front = true;
            out.push_str(&blank(line));
        } else if in_front {
            if line.trim_end() == "---" || line.trim_end() == "..." {
                in_front = false;
            }
            out.push_str(&blank(line));
        } else if let Some(f) = &fence {
            if t.starts_with(f.as_str()) {
                fence = None;
            }
            out.push_str(&blank(line));
        } else if t.starts_with("```") || t.starts_with("~~~") {
            fence = Some(t[..3].to_owned());
            out.push_str(&blank(line));
        } else {
            out.push_str(&mask_inline(line));
        }
        if cr {
            out.push('\r');
        }
        first = false;
    }
    out
}

fn mask_inline(line: &str) -> String {
    use std::sync::OnceLock;
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r"`[^`]*`|\]\([^)]*\)|<[^>\n]*>|https?://\S+").expect("static regex")
    });
    re.replace_all(line, |c: &regex::Captures| {
        let m = &c[0];
        if let Some(rest) = m.strip_prefix(']') {
            // Keep the "]" so that the link text stays a sentence of its own.
            format!("]{}", " ".repeat(rest.encode_utf16().count()))
        } else {
            " ".repeat(m.encode_utf16().count())
        }
    })
    .into_owned()
}

fn encode_form(pairs: &[(&str, &str)]) -> String {
    let mut s = String::new();
    for (k, v) in pairs {
        if !s.is_empty() {
            s.push('&');
        }
        for part in [k, v] {
            for b in part.bytes() {
                if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                    s.push(b as char);
                } else {
                    s.push_str(&format!("%{b:02X}"));
                }
            }
            if part == k {
                s.push('=');
            }
        }
    }
    s
}

/// Checks `text` with the LanguageTool server of `tool`.
///
/// # Errors
/// The tool is disabled or remote without `allow_remote`, the server is unreachable or
/// slow, or its answer is not LanguageTool JSON.
pub fn check(tool: &LintTool, text: &str) -> Result<Vec<DiagItem>, String> {
    let url = tool
        .url
        .as_deref()
        .unwrap_or(DEFAULT_LT_URL)
        .trim_end_matches('/');
    if let Some(m) = &tool.disabled {
        return Err(m.clone());
    }
    if !tool.allow_remote && !is_loopback_url(url) {
        return Err(format!(
            "{url} is not on this machine (allow_remote is off)"
        ));
    }
    let masked = mask_markdown(text);
    let body = encode_form(&[
        ("text", &masked),
        ("language", tool.language.as_deref().unwrap_or("auto")),
    ]);
    let timeout = Duration::from_secs(tool.timeout_s.max(1));
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        // A redirect could leave this machine.
        .max_redirects(0)
        .http_status_as_error(true)
        .build()
        .into();
    let mut resp = agent
        .post(&format!("{url}/v2/check"))
        .header("Accept", "application/json")
        .content_type("application/x-www-form-urlencoded")
        .send(body)
        .map_err(|e| format!("{} unreachable: {e}", tool.name))?;
    let json = resp
        .body_mut()
        .with_config()
        .limit(32 << 20)
        .read_to_string()
        .map_err(|e| format!("{}: {e}", tool.name))?;
    parse(&json, &masked, &tool.name)
}
