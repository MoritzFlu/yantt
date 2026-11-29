//! Tolerant parsing of Better BibTeX answers and of export files. Unknown fields
//! are ignored; entries without a citation key are skipped.

use crate::model::{Attachment, Entry};
use serde_json::Value;

fn str_of(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// "Smith", "Smith & Jones", "Smith et al.".
#[must_use]
pub fn short_authors(families: &[String]) -> String {
    match families {
        [] => String::new(),
        [a] => a.clone(),
        [a, b] => format!("{a} & {b}"),
        [a, ..] => format!("{a} et al."),
    }
}

/// `(display name "Given Family", family)` of a CSL name object.
fn csl_name(v: &Value) -> Option<(String, String)> {
    let family = str_of(v.get("family"));
    let given = str_of(v.get("given"));
    match (family, given) {
        (Some(f), Some(g)) => Some((format!("{g} {f}"), f)),
        (Some(f), None) => Some((f.clone(), f)),
        (None, Some(g)) => Some((g.clone(), g)),
        (None, None) => {
            let l = str_of(v.get("literal"))?;
            Some((l.clone(), l))
        }
    }
}

fn first_year(s: &str) -> Option<String> {
    let b = s.as_bytes();
    (0..b.len().saturating_sub(3))
        .find(|&i| {
            b[i..i + 4].iter().all(u8::is_ascii_digit)
                && (i == 0 || !b[i - 1].is_ascii_digit())
                && b.get(i + 4).is_none_or(|c| !c.is_ascii_digit())
        })
        .map(|i| s[i..i + 4].to_owned())
}

fn csl_year(v: &Value) -> Option<String> {
    if let Some(issued) = v.get("issued") {
        if let Some(y) = issued
            .get("date-parts")
            .and_then(|d| d.get(0))
            .and_then(|d| d.get(0))
            .and_then(|y| str_of(Some(y)))
        {
            return Some(y);
        }
        for k in ["literal", "raw"] {
            if let Some(y) = str_of(issued.get(k)).and_then(|s| first_year(&s)) {
                return Some(y);
            }
        }
    }
    str_of(v.get("year")).and_then(|s| first_year(&s))
}

/// Zotero item key: an explicit key field, or the last segment of an item URI.
fn item_key(v: &Value) -> Option<String> {
    let ok = |s: &str| s.len() == 8 && s.bytes().all(|b| b.is_ascii_alphanumeric());
    for k in ["key", "itemKey", "zotero-key"] {
        if let Some(s) = str_of(v.get(k)).filter(|s| ok(s)) {
            return Some(s);
        }
    }
    let id = str_of(v.get("id"))?;
    let last = id.rsplit('/').next()?;
    (id.contains("/items/") && ok(last)).then(|| last.to_owned())
}

fn has_pdf(v: &Value) -> Option<bool> {
    let atts = v.get("attachments")?.as_array()?;
    Some(atts.iter().any(|a| {
        str_of(a.get("path")).is_some_and(|p| p.to_ascii_lowercase().ends_with(".pdf"))
            || str_of(a.get("mimeType")).is_some_and(|m| m == "application/pdf")
    }))
}

/// One CSL-JSON item (a Better BibTeX `item.search` hit or an entry of an export file).
#[must_use]
pub fn csl_entry(v: &Value) -> Option<Entry> {
    // A Better BibTeX search hit has `citekey` (empty when it has none); an export
    // file has `citation-key` or, in Better CSL JSON, the key as `id`.
    let citekey = if v.get("citekey").is_some() {
        str_of(v.get("citekey"))?
    } else {
        str_of(v.get("citation-key"))
            .or_else(|| str_of(v.get("id")).filter(|s| !s.contains('/') && !s.contains(':')))?
    };
    let names: Vec<(String, String)> = ["author", "editor"]
        .iter()
        .filter_map(|k| v.get(*k).and_then(Value::as_array))
        .find(|a| !a.is_empty())
        .map(|a| a.iter().filter_map(csl_name).collect())
        .unwrap_or_default();
    let families: Vec<String> = names.iter().map(|n| n.1.clone()).collect();
    Some(Entry {
        title: str_of(v.get("title")).unwrap_or_default(),
        authors: names.into_iter().map(|n| n.0).collect(),
        short_authors: short_authors(&families),
        year: csl_year(v),
        key: item_key(v),
        has_pdf: has_pdf(v),
        citekey,
    })
}

/// Entries of a JSON array of CSL items; items that are not objects are skipped.
#[must_use]
pub fn csl_entries(v: &Value) -> Vec<Entry> {
    v.as_array()
        .map(|a| a.iter().filter_map(csl_entry).collect())
        .unwrap_or_default()
}

/// The `result` of a JSON-RPC answer.
///
/// # Errors
/// The `error` object, or a body that is no JSON-RPC answer.
pub fn rpc_result(body: &str) -> Result<Value, crate::ZError> {
    let v: Value =
        serde_json::from_str(body).map_err(|e| crate::ZError::Protocol(e.to_string()))?;
    if let Some(e) = v.get("error").filter(|e| !e.is_null()) {
        return Err(crate::ZError::Rpc {
            code: e.get("code").and_then(Value::as_i64).unwrap_or(0),
            message: str_of(e.get("message")).unwrap_or_default(),
        });
    }
    v.get("result")
        .cloned()
        .ok_or_else(|| crate::ZError::Protocol("no result".to_owned()))
}

/// Attachments from an `item.attachments` result.
#[must_use]
pub fn attachments(v: &Value) -> Vec<Attachment> {
    let key_of = |open: &str| {
        let (head, key) = open.rsplit_once('/')?;
        let key = key.split('?').next()?;
        (head.ends_with("/items") && !key.is_empty()).then(|| key.to_owned())
    };
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    let open = str_of(x.get("open"));
                    let key = str_of(x.get("key")).or_else(|| open.as_deref().and_then(key_of))?;
                    Some(Attachment {
                        key,
                        path: str_of(x.get("path")),
                        open,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Parses an export file: CSL-JSON (a JSON array) or BibTeX/BibLaTeX.
#[must_use]
pub fn export_entries(text: &str) -> Vec<Entry> {
    let t = text.trim_start_matches('\u{feff}').trim_start();
    if t.starts_with('[') || t.starts_with('{') {
        return match serde_json::from_str::<Value>(t) {
            Ok(v) if v.is_array() => csl_entries(&v),
            Ok(v) => v.get("items").map(csl_entries).unwrap_or_default(),
            Err(_) => Vec::new(),
        };
    }
    bib_entries(t)
}

/// Minimal BibTeX reader: entry key, `title`, `author`, `year` (or the year of
/// `date`). Strings, comments and preambles are skipped; braces and quotes nest.
#[must_use]
pub fn bib_entries(text: &str) -> Vec<Entry> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(off) = text[i..].find('@') {
        i += off + 1;
        let ty_start = i;
        while i < b.len() && b[i].is_ascii_alphabetic() {
            i += 1;
        }
        let ty = text[ty_start..i].to_ascii_lowercase();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() || b[i] != b'{' || ty.is_empty() {
            continue;
        }
        i += 1;
        let body_start = i;
        let mut depth = 1usize;
        while i < b.len() && depth > 0 {
            match b[i] {
                b'\\' => i += 1,
                b'{' => depth += 1,
                b'}' => depth -= 1,
                _ => {}
            }
            i += 1;
        }
        let end = if depth == 0 { i - 1 } else { i.min(b.len()) };
        let body = text.get(body_start..end).unwrap_or("");
        if matches!(ty.as_str(), "comment" | "string" | "preamble") {
            continue;
        }
        if let Some(e) = bib_entry(body) {
            out.push(e);
        }
    }
    out
}

fn bib_entry(body: &str) -> Option<Entry> {
    let (key, rest) = body.split_once(',')?;
    let key = key.trim();
    if key.is_empty() || key.contains(char::is_whitespace) {
        return None;
    }
    let fields = bib_fields(rest);
    let get = |n: &str| fields.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_str());
    let names: Vec<(String, String)> = get("author")
        .or_else(|| get("editor"))
        .map(split_authors)
        .unwrap_or_default();
    let families: Vec<String> = names.iter().map(|n| n.1.clone()).collect();
    Some(Entry {
        citekey: key.to_owned(),
        title: get("title").map(clean_tex).unwrap_or_default(),
        authors: names.into_iter().map(|n| n.0).collect(),
        short_authors: short_authors(&families),
        year: get("year").or_else(|| get("date")).and_then(first_year),
        key: None,
        has_pdf: None,
    })
}

/// `name = value` pairs; values are `{...}`, `"..."` or bare words, lower-case names.
fn bib_fields(s: &str) -> Vec<(String, String)> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b',') {
            i += 1;
        }
        let ns = i;
        while i < b.len() && (b[i].is_ascii_alphanumeric() || matches!(b[i], b'-' | b'_' | b':')) {
            i += 1;
        }
        if i == ns {
            i += 1;
            continue;
        }
        let name = s[ns..i].to_ascii_lowercase();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() || b[i] != b'=' {
            continue;
        }
        i += 1;
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let vs = i;
        match b.get(i) {
            Some(b'{') => {
                let mut d = 0usize;
                while i < b.len() {
                    match b[i] {
                        b'\\' => i += 1,
                        b'{' => d += 1,
                        b'}' => {
                            d -= 1;
                            if d == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    i += 1;
                }
                let end = i.min(b.len());
                out.push((name, s[vs + 1..end].to_owned()));
                i += 1;
            }
            Some(b'"') => {
                i += 1;
                let mut d = 0usize;
                while i < b.len() && !(b[i] == b'"' && d == 0) {
                    match b[i] {
                        b'\\' => i += 1,
                        b'{' => d += 1,
                        b'}' => d = d.saturating_sub(1),
                        _ => {}
                    }
                    i += 1;
                }
                let end = i.min(b.len());
                out.push((name, s[vs + 1..end].to_owned()));
                i += 1;
            }
            _ => {
                while i < b.len() && b[i] != b',' && !b[i].is_ascii_whitespace() {
                    i += 1;
                }
                out.push((name, s[vs..i].to_owned()));
            }
        }
    }
    out
}

/// Drops braces and the most common escapes.
fn clean_tex(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '{' | '}' => {}
            '\\' => {
                if let Some(&n) = it.peek()
                    && matches!(n, '&' | '%' | '_' | '#' | '$')
                {
                    out.push(n);
                    it.next();
                }
            }
            c if c.is_whitespace() => {
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            c => out.push(c),
        }
    }
    out.trim().to_owned()
}

/// Splits `A and B` (top-level only) into `(Given Family, Family)`.
fn split_authors(s: &str) -> Vec<(String, String)> {
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0usize, 0usize);
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'{' => depth += 1,
            b'}' => depth = depth.saturating_sub(1),
            _ if depth == 0 && s[i..].starts_with(" and ") => {
                parts.push(&s[start..i]);
                i += 5;
                start = i;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    parts.push(&s[start..]);
    parts
        .into_iter()
        .filter_map(|p| {
            let p = p.trim();
            if p.is_empty() || p == "others" {
                return None;
            }
            if let Some((fam, given)) = p.split_once(',') {
                let (fam, given) = (clean_tex(fam), clean_tex(given));
                let full = if given.is_empty() {
                    fam.clone()
                } else {
                    format!("{given} {fam}")
                };
                Some((full, fam))
            } else if p.starts_with('{') && p.ends_with('}') {
                let n = clean_tex(p);
                Some((n.clone(), n))
            } else {
                let n = clean_tex(p);
                let fam = n.rsplit(' ').next().unwrap_or(&n).to_owned();
                Some((n, fam))
            }
        })
        .collect()
}

/// The entries of a BibTeX/BibLaTeX text as `(citation key, verbatim text)`, in file
/// order. Only entries (`@type{key, ...}`) are returned; `@comment`, `@string` and
/// `@preamble` are skipped. Braces and quotes inside values are balanced by brace
/// counting, so a `}` inside a quoted or braced value does not end the entry early.
#[must_use]
pub fn bib_blocks(text: &str) -> Vec<(String, String)> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(off) = text[i..].find('@') {
        let at = i + off;
        // Only at the start of a line (after blanks).
        if !text[..at]
            .rsplit('\n')
            .next()
            .unwrap_or("")
            .trim()
            .is_empty()
        {
            i = at + 1;
            continue;
        }
        let Some(open) = text[at..].find('{').map(|o| at + o) else {
            break;
        };
        let kind = text[at + 1..open].trim().to_ascii_lowercase();
        let mut depth = 0usize;
        let mut end = None;
        for (j, &c) in b.iter().enumerate().skip(open) {
            if c == b'{' {
                depth += 1;
            } else if c == b'}' {
                depth -= 1;
                if depth == 0 {
                    end = Some(j + 1);
                    break;
                }
            }
        }
        let Some(end) = end else { break };
        if !matches!(kind.as_str(), "comment" | "string" | "preamble") {
            let body = &text[open + 1..end - 1];
            let key = body.split(',').next().unwrap_or("").trim();
            if !key.is_empty() {
                out.push((key.to_owned(), text[at..end].to_owned()));
            }
        }
        i = end;
    }
    out
}
