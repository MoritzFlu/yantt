//! Query language and evaluation over an [`IndexSnap`].
//!
//! ```text
//! words            bare words, all must occur (whole words, case-insensitive)
//! "exact phrase"   substring of the text (whitespace collapsed)
//! re:/regex/       Rust regex over the lowercased text, case-insensitive
//! type:x topic:x   facets (repeatable, AND)
//! folder:a/b       note is in a/b or below
//! created:>=DATE   also >, <=, <, =; DATE is YYYY-MM-DD
//! before:DATE      same as created:<DATE
//! after:DATE       same as created:>DATE
//! has:tasks        note has task items
//! links:path       note links to path (wiki-link or Markdown link)
//! -clause          negation of any of the above
//! ```

use crate::frontmatter::Date;
use crate::store::{FacetKey, IndexSnap, NoteEntry, NoteId, norm, tokens};
use rayon::prelude::*;
use regex::{Regex, RegexBuilder};
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use yantt_core_types::VaultPath;

/// Longest accepted query.
pub const MAX_QUERY_BYTES: usize = 2048;
/// Most clauses in one query.
pub const MAX_CLAUSES: usize = 32;
/// Default time cap of regex evaluation.
pub const REGEX_CAP: Duration = Duration::from_secs(2);
/// Longest snippet in characters.
pub const SNIPPET_CHARS: usize = 120;

/// Why a query could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryError(pub String);

impl std::fmt::Display for QueryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for QueryError {}

fn bad<T>(m: impl Into<String>) -> Result<T, QueryError> {
    Err(QueryError(m.into()))
}

/// Comparison of a `created:` clause.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateOp {
    /// `>=`
    Ge,
    /// `>`
    Gt,
    /// `<=`
    Le,
    /// `<`
    Lt,
    /// `=` or no operator.
    Eq,
}

/// A compiled regular expression.
#[derive(Clone, Debug)]
pub struct Re(pub Regex);

impl PartialEq for Re {
    fn eq(&self, o: &Self) -> bool {
        self.0.as_str() == o.0.as_str()
    }
}
impl Eq for Re {}

/// One condition of a query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A word (normalised).
    Term(String),
    /// A phrase (normalised, whitespace collapsed).
    Phrase(String),
    /// A regular expression.
    Regex(Re),
    /// `type:`
    Type(String),
    /// `topic:`
    Topic(String),
    /// `folder:`
    Folder(String),
    /// `has:`
    Has(String),
    /// `in:`
    In(String),
    /// `links:`
    Links(VaultPath),
    /// `created:`, `before:`, `after:`
    Created(DateOp, Date),
}

/// A condition and whether it is negated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clause {
    /// `-clause`
    pub neg: bool,
    /// The condition.
    pub kind: Kind,
}

/// A parsed query. All clauses must hold.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    /// Conditions, in written order.
    pub clauses: Vec<Clause>,
}

struct Tok {
    neg: bool,
    key: Option<String>,
    value: String,
    quoted: bool,
    regex: bool,
}

fn tokenize(s: &str) -> Result<Vec<Tok>, QueryError> {
    let mut out = Vec::new();
    let mut rest = s.trim_start();
    while !rest.is_empty() {
        let mut neg = false;
        if let Some(r) = rest.strip_prefix('-')
            && r.chars().next().is_some_and(|c| !c.is_whitespace())
        {
            neg = true;
            rest = r;
        }
        let mut tok = Tok {
            neg,
            key: None,
            value: String::new(),
            quoted: false,
            regex: false,
        };
        let read_quoted = |r: &str| -> (String, usize) {
            let body = &r[1..];
            match body.find('"') {
                Some(i) => (body[..i].to_owned(), i + 2),
                None => (body.to_owned(), r.len()),
            }
        };
        if rest.starts_with('"') {
            let (v, n) = read_quoted(rest);
            tok.value = v;
            tok.quoted = true;
            rest = &rest[n..];
        } else if let Some(r) = rest.strip_prefix("re:") {
            let Some(body) = r.strip_prefix('/') else {
                return bad("regex must be written re:/.../");
            };
            let b = body.as_bytes();
            let mut i = 0;
            let mut end = None;
            while i < b.len() {
                match b[i] {
                    b'\\' => i += 1,
                    b'/' => {
                        end = Some(i);
                        break;
                    }
                    _ => {}
                }
                i += 1;
            }
            let Some(end) = end else {
                return bad("unterminated regex, expected closing '/'");
            };
            tok.regex = true;
            tok.value = body[..end].to_owned();
            rest = &body[end + 1..];
        } else {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let word = &rest[..end];
            match word.find(':') {
                Some(i) if i > 0 && word[..i].chars().all(|c| c.is_ascii_alphabetic()) => {
                    tok.key = Some(word[..i].to_ascii_lowercase());
                    if rest[i + 1..].starts_with('"') {
                        let (v, n) = read_quoted(&rest[i + 1..]);
                        tok.value = v;
                        tok.quoted = true;
                        rest = &rest[i + 1 + n..];
                    } else {
                        tok.value = word[i + 1..].to_owned();
                        rest = &rest[end..];
                    }
                }
                _ => {
                    tok.value = word.to_owned();
                    rest = &rest[end..];
                }
            }
        }
        out.push(tok);
        rest = rest.trim_start();
        if out.len() > MAX_CLAUSES * 2 {
            return bad("query too long");
        }
    }
    Ok(out)
}

fn parse_date(v: &str) -> Result<Date, QueryError> {
    Date::parse_prefix(v).filter(|_| v.len() == 10).map_or_else(
        || bad(format!("invalid date '{v}', expected YYYY-MM-DD")),
        Ok,
    )
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Query {
    /// Parses `s`. Unknown `key:` prefixes are ordinary words.
    pub fn parse(s: &str) -> Result<Query, QueryError> {
        if s.len() > MAX_QUERY_BYTES {
            return bad("query too long");
        }
        let mut clauses = Vec::new();
        for t in tokenize(s)? {
            let neg = t.neg;
            let mut push = |kind| clauses.push(Clause { neg, kind });
            if t.regex {
                let re = RegexBuilder::new(&t.value)
                    .case_insensitive(true)
                    .size_limit(4 << 20)
                    .dfa_size_limit(8 << 20)
                    .nest_limit(64)
                    .build()
                    .map_err(|e| QueryError(format!("bad regex: {e}")))?;
                push(Kind::Regex(Re(re)));
                continue;
            }
            if t.quoted && t.key.is_none() {
                let p = norm(&collapse_ws(&t.value));
                if !p.is_empty() {
                    push(Kind::Phrase(p));
                }
                continue;
            }
            match t.key.as_deref() {
                Some(
                    k @ ("type" | "topic" | "folder" | "has" | "in" | "links" | "created"
                    | "before" | "after"),
                ) => {
                    let v = t.value.trim();
                    if v.is_empty() {
                        return bad(format!("'{k}:' needs a value"));
                    }
                    match k {
                        "type" => push(Kind::Type(norm(v))),
                        "topic" => push(Kind::Topic(norm(v))),
                        "folder" => {
                            let f = v.trim_matches('/');
                            if f.is_empty() {
                                return bad("'folder:' needs a folder name");
                            }
                            push(Kind::Folder(norm(f)));
                        }
                        "has" => match v {
                            "tasks" => push(Kind::Has("tasks".into())),
                            _ => return bad(format!("unknown has: '{v}' (known: tasks)")),
                        },
                        "in" => match v {
                            "todos" => push(Kind::In("todos".into())),
                            _ => return bad(format!("unknown in: '{v}' (known: todos)")),
                        },
                        "links" => match VaultPath::from_rel(v) {
                            Ok(p) => push(Kind::Links(p)),
                            Err(e) => return bad(format!("links: {e}")),
                        },
                        "created" => {
                            let (op, d) = if let Some(d) = v.strip_prefix(">=") {
                                (DateOp::Ge, d)
                            } else if let Some(d) = v.strip_prefix("<=") {
                                (DateOp::Le, d)
                            } else if let Some(d) = v.strip_prefix('>') {
                                (DateOp::Gt, d)
                            } else if let Some(d) = v.strip_prefix('<') {
                                (DateOp::Lt, d)
                            } else {
                                (DateOp::Eq, v.strip_prefix('=').unwrap_or(v))
                            };
                            push(Kind::Created(op, parse_date(d)?));
                        }
                        "before" => push(Kind::Created(DateOp::Lt, parse_date(v)?)),
                        _ => push(Kind::Created(DateOp::Gt, parse_date(v)?)),
                    }
                }
                _ => {
                    let word = if t.key.is_some() {
                        format!("{}:{}", t.key.as_deref().unwrap_or(""), t.value)
                    } else {
                        t.value.clone()
                    };
                    let lc = norm(&word);
                    let toks: Vec<&str> = tokens(&lc).collect();
                    if toks.is_empty() {
                        continue;
                    }
                    if neg && (toks.len() > 1 || toks[0] != lc) {
                        // -foo-bar excludes the text "foo-bar", not each word.
                        push(Kind::Phrase(lc));
                    } else {
                        for w in toks {
                            push(Kind::Term(w.to_owned()));
                        }
                    }
                }
            }
        }
        if clauses.len() > MAX_CLAUSES {
            return bad("too many clauses");
        }
        Ok(Query { clauses })
    }
}

/// One search result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    /// Note path.
    pub path: VaultPath,
    /// Note title.
    pub title: String,
    /// Frontmatter type.
    pub type_: Option<String>,
    /// Frontmatter topics.
    pub topics: Vec<String>,
    /// 1-based file line of the first match in the body; 0 when the body has none
    /// (a facet-only query, or a match in the title).
    pub line: u32,
    /// Single line of at most [`SNIPPET_CHARS`] characters around the first match
    /// (the first non-empty body line when there is no body match).
    pub snippet: String,
}

/// Result of [`search`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchResult {
    /// Best `limit` hits.
    pub hits: Vec<Hit>,
    /// Number of matching notes (those evaluated, if `partial`).
    pub total: usize,
    /// The regex time cap was hit; matches may be missing.
    pub partial: bool,
}

fn intersect(a: &[NoteId], b: &[NoteId]) -> Vec<NoteId> {
    let (s, l) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if l.len() > s.len().saturating_mul(16) {
        return s
            .iter()
            .copied()
            .filter(|x| l.binary_search(x).is_ok())
            .collect();
    }
    let mut out = Vec::with_capacity(s.len());
    let (mut i, mut j) = (0, 0);
    while i < s.len() && j < l.len() {
        match s[i].cmp(&l[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                out.push(s[i]);
                i += 1;
                j += 1;
            }
        }
    }
    out
}

fn subtract(a: &[NoteId], b: &[NoteId]) -> Vec<NoteId> {
    if b.len() < a.len() / 16 {
        let mut out = a.to_vec();
        out.retain(|x| b.binary_search(x).is_err());
        return out;
    }
    let mut out = Vec::with_capacity(a.len());
    let mut j = 0;
    for &x in a {
        while j < b.len() && b[j] < x {
            j += 1;
        }
        if j >= b.len() || b[j] != x {
            out.push(x);
        }
    }
    out
}

fn created_ids(snap: &IndexSnap, op: DateOp, d: Date) -> Vec<NoteId> {
    let v = &snap.by_created;
    let lo = v.partition_point(|(x, _)| *x < d);
    let hi = v.partition_point(|(x, _)| *x <= d);
    let r = match op {
        DateOp::Ge => lo..v.len(),
        DateOp::Gt => hi..v.len(),
        DateOp::Le => 0..hi,
        DateOp::Lt => 0..lo,
        DateOp::Eq => lo..hi,
    };
    let mut ids: Vec<NoteId> = v[r].iter().map(|&(_, id)| id).collect();
    ids.sort_unstable();
    ids
}

/// Word occurrences: `needle` delimited by non-alphanumerics (or text ends).
fn find_word(text: &str, needle: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(i) = text[from..].find(needle) {
        let s = from + i;
        let e = s + needle.len();
        let before = text[..s]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric());
        let after = text[e..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric());
        if before && after {
            return Some(s);
        }
        from = s + text[s..].chars().next().map_or(1, char::len_utf8);
    }
    None
}

/// What the evaluation of the scan clauses (phrases, regexes) needs.
struct Scanner<'a> {
    pos_phrases: Vec<&'a str>,
    neg_phrases: Vec<&'a str>,
    pos_re: Vec<&'a Regex>,
    neg_re: Vec<&'a Regex>,
}

impl Scanner<'_> {
    fn is_empty(&self) -> bool {
        self.pos_phrases.is_empty()
            && self.neg_phrases.is_empty()
            && self.pos_re.is_empty()
            && self.neg_re.is_empty()
    }

    fn matches(&self, text: &str) -> bool {
        self.pos_phrases.iter().all(|p| text.contains(p))
            && self.pos_re.iter().all(|r| r.is_match(text))
            && !self.neg_phrases.iter().any(|p| text.contains(p))
            && !self.neg_re.iter().any(|r| r.is_match(text))
    }
}

/// Runs `q` with the default regex cap.
pub fn search(snap: &IndexSnap, q: &Query, limit: usize) -> SearchResult {
    search_with(snap, q, limit, REGEX_CAP)
}

/// Runs `q`; scans with regexes stop after `regex_cap` and flag the result partial.
pub fn search_with(snap: &IndexSnap, q: &Query, limit: usize, regex_cap: Duration) -> SearchResult {
    let mut pos: Vec<Cow<[NoteId]>> = Vec::new();
    let mut neg: Vec<Cow<[NoteId]>> = Vec::new();
    let mut sc = Scanner {
        pos_phrases: vec![],
        neg_phrases: vec![],
        pos_re: vec![],
        neg_re: vec![],
    };
    let mut needles: Vec<&Kind> = Vec::new();
    for c in &q.clauses {
        let list: Option<Cow<[NoteId]>> = match &c.kind {
            Kind::Term(t) => Some(Cow::Borrowed(snap.term(t))),
            Kind::Type(v) => Some(Cow::Borrowed(snap.facet(FacetKey::Type, v))),
            Kind::Topic(v) => Some(Cow::Borrowed(snap.facet(FacetKey::Topic, v))),
            Kind::Folder(v) => Some(Cow::Borrowed(snap.facet(FacetKey::Folder, v))),
            Kind::Has(v) => Some(Cow::Borrowed(snap.facet(FacetKey::Has, v))),
            Kind::In(v) => Some(Cow::Borrowed(snap.facet(FacetKey::In, v))),
            Kind::Links(p) => Some(Cow::Owned(snap.by_path.get(p).map_or_else(
                Vec::new,
                |&id| {
                    let mut v: Vec<NoteId> =
                        snap.backlinks[id as usize].iter().map(|b| b.from).collect();
                    v.dedup();
                    v
                },
            ))),
            Kind::Created(op, d) => Some(Cow::Owned(created_ids(snap, *op, *d))),
            Kind::Phrase(p) => {
                if c.neg {
                    sc.neg_phrases.push(p);
                } else {
                    sc.pos_phrases.push(p);
                    // Words fully inside the phrase must occur as terms.
                    let ws: Vec<&str> = p.split(' ').collect();
                    if ws.len() > 2 {
                        for w in &ws[1..ws.len() - 1] {
                            let ts: Vec<&str> = tokens(w).collect();
                            if ts.len() == 1 && ts[0] == *w {
                                pos.push(Cow::Borrowed(snap.term(w)));
                            }
                        }
                    }
                }
                None
            }
            Kind::Regex(r) => {
                if c.neg {
                    sc.neg_re.push(&r.0);
                } else {
                    sc.pos_re.push(&r.0);
                }
                None
            }
        };
        if let Some(l) = list {
            if c.neg { neg.push(l) } else { pos.push(l) }
        }
        if !c.neg && matches!(c.kind, Kind::Term(_) | Kind::Phrase(_) | Kind::Regex(_)) {
            needles.push(&c.kind);
        }
    }

    pos.sort_by_key(|l| l.len());
    let mut cands: Vec<NoteId> = match pos.split_first() {
        None => (0..snap.notes.len() as NoteId).collect(),
        Some((first, rest)) => {
            let mut cur = first.to_vec();
            for l in rest {
                if cur.is_empty() {
                    break;
                }
                cur = intersect(&cur, l);
            }
            cur
        }
    };
    for l in &neg {
        if cands.is_empty() {
            break;
        }
        cands = subtract(&cands, l);
    }

    let mut partial = false;
    if !sc.is_empty() && !cands.is_empty() {
        let start = Instant::now();
        let has_re = !sc.pos_re.is_empty() || !sc.neg_re.is_empty();
        let timed_out = AtomicBool::new(false);
        let kept: Vec<Option<NoteId>> = cands
            .par_iter()
            .map(|&id| {
                if has_re && (timed_out.load(Ordering::Relaxed) || start.elapsed() >= regex_cap) {
                    timed_out.store(true, Ordering::Relaxed);
                    return None;
                }
                sc.matches(&snap.notes[id as usize].text_lc).then_some(id)
            })
            .collect();
        partial = timed_out.load(Ordering::Relaxed);
        cands = kept.into_iter().flatten().collect();
    }

    let total = cands.len();
    // Rank: weakest location among the needles (title 3, heading 2, body 1), then
    // newest first, then path.
    let mut scored: Vec<(u8, i128, NoteId)> = cands
        .iter()
        .map(|&id| {
            let n = &snap.notes[id as usize];
            let score = if needles.is_empty() {
                0
            } else {
                needles
                    .iter()
                    .map(|k| location_score(n, k))
                    .min()
                    .unwrap_or(0)
            };
            (score, n.mtime_ns, id)
        })
        .collect();
    let order = |a: &(u8, i128, NoteId), b: &(u8, i128, NoteId)| {
        b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then_with(|| {
            snap.notes[a.2 as usize]
                .path
                .cmp(&snap.notes[b.2 as usize].path)
        })
    };
    if limit < scored.len() {
        if limit > 0 {
            scored.select_nth_unstable_by(limit - 1, order);
        }
        scored.truncate(limit);
    }
    scored.sort_by(order);
    let hits = scored
        .iter()
        .map(|&(_, _, id)| make_hit(&snap.notes[id as usize], &needles))
        .collect();
    SearchResult {
        hits,
        total,
        partial,
    }
}

fn location_score(n: &NoteEntry, k: &Kind) -> u8 {
    let in_text = |t: &str| match k {
        Kind::Term(w) => find_word(t, w).is_some(),
        Kind::Phrase(p) => t.contains(p.as_str()),
        Kind::Regex(r) => r.0.is_match(t),
        _ => false,
    };
    if in_text(&n.title_lc) {
        3
    } else if !n.headings_lc.is_empty() && in_text(&n.headings_lc) {
        2
    } else {
        1
    }
}

fn first_match(n: &NoteEntry, needles: &[&Kind]) -> Option<usize> {
    let t: &str = &n.text_lc;
    needles
        .iter()
        .filter_map(|k| match k {
            Kind::Term(w) => find_word(t, w),
            Kind::Phrase(p) => t.find(p.as_str()),
            Kind::Regex(r) => r.0.find(t).map(|m| m.start()),
            _ => None,
        })
        .min()
}

fn make_hit(n: &NoteEntry, needles: &[&Kind]) -> Hit {
    let (line, snippet) = match first_match(n, needles) {
        Some(off) => {
            let lc: &str = &n.text_lc;
            let idx = lc[..off].matches('\n').count();
            let ls = lc[..off].rfind('\n').map_or(0, |i| i + 1);
            let col = lc[ls..off].chars().count();
            let orig = n.text.split('\n').nth(idx).unwrap_or("");
            (
                n.body_line_offset + idx as u32 + 1,
                window(orig.trim_end_matches('\r'), col),
            )
        }
        None => {
            let first = n.text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
            (0, window(first, 0))
        }
    };
    Hit {
        path: n.path.clone(),
        title: n.title.clone(),
        type_: n.meta.type_.clone(),
        topics: n.meta.topics.clone(),
        line,
        snippet,
    }
}

/// At most [`SNIPPET_CHARS`] characters of `line`, starting a bit before `col`.
fn window(line: &str, col: usize) -> String {
    let chars: Vec<char> = line.trim_start().chars().collect();
    let lead = line.chars().count() - line.trim_start().chars().count();
    let col = col.saturating_sub(lead).min(chars.len());
    let start = col.saturating_sub(SNIPPET_CHARS / 3);
    let end = (start + SNIPPET_CHARS).min(chars.len());
    let s: String = chars[start..end].iter().collect();
    s.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Index;
    use std::path::Path;
    use std::sync::Arc;
    use yantt_vault::fs::{Fs, MemFs};

    fn parse(s: &str) -> Vec<(bool, Kind)> {
        Query::parse(s)
            .unwrap()
            .clauses
            .into_iter()
            .map(|c| (c.neg, c.kind))
            .collect()
    }

    fn d(y: i32, m: u8, d: u8) -> Date {
        Date { y, m, d }
    }

    #[test]
    fn parser_table() {
        use Kind::*;
        let t = |s: &str| Term(s.into());
        assert_eq!(parse("Foo bar"), [(false, t("foo")), (false, t("bar"))]);
        assert_eq!(parse("  "), []);
        assert_eq!(parse("-foo"), [(true, t("foo"))]);
        assert_eq!(parse("-foo-bar"), [(true, Phrase("foo-bar".into()))]);
        assert_eq!(parse("foo-bar"), [(false, t("foo")), (false, t("bar"))]);
        assert_eq!(
            parse("\"Exact  Phrase\""),
            [(false, Phrase("exact phrase".into()))]
        );
        assert_eq!(parse("-\"a b\""), [(true, Phrase("a b".into()))]);
        assert_eq!(
            parse("\"unterminated one"),
            [(false, Phrase("unterminated one".into()))]
        );
        assert_eq!(
            parse("type:Idea -topic:X topic:\"a b\""),
            [
                (false, Type("idea".into())),
                (true, Topic("x".into())),
                (false, Topic("a b".into())),
            ]
        );
        assert_eq!(parse("folder:/a/b/"), [(false, Folder("a/b".into()))]);
        assert_eq!(parse("has:tasks"), [(false, Has("tasks".into()))]);
        assert_eq!(
            parse("links:a/b.md"),
            [(false, Links(VaultPath::from_rel("a/b.md").unwrap()))]
        );
        assert_eq!(
            parse("created:>=2026-01-01"),
            [(false, Created(DateOp::Ge, d(2026, 1, 1)))]
        );
        assert_eq!(
            parse("created:<2026-01-01"),
            [(false, Created(DateOp::Lt, d(2026, 1, 1)))]
        );
        assert_eq!(
            parse("created:2026-01-01"),
            [(false, Created(DateOp::Eq, d(2026, 1, 1)))]
        );
        assert_eq!(
            parse("before:2026-02-02"),
            [(false, Created(DateOp::Lt, d(2026, 2, 2)))]
        );
        assert_eq!(
            parse("after:2026-02-02"),
            [(false, Created(DateOp::Gt, d(2026, 2, 2)))]
        );
        let re = parse("re:/a b\\/c+/ x");
        assert!(matches!(&re[0].1, Regex(r) if r.0.as_str() == "a b\\/c+"));
        assert_eq!(re[1], (false, t("x")));
        assert!(matches!(&parse("-re:/x/")[0], (true, Regex(_))));
        // Unknown prefixes are plain words; punctuation-only words vanish.
        assert_eq!(
            parse("http://x.org"),
            [(false, t("http")), (false, t("x")), (false, t("org"))]
        );
        assert_eq!(parse("foo: && ,"), [(false, t("foo"))]);
        assert_eq!(
            parse("Straße ÄRGER"),
            [(false, t("straße")), (false, t("ärger"))]
        );
    }

    #[test]
    fn parser_errors() {
        for s in [
            "type:",
            "created:>=2026-13-01",
            "created:yesterday",
            "created:2026-1-1",
            "re:/(unclosed/",
            "re:/abc",
            "re:abc",
            "has:friends",
            "links:../x",
            "folder:/",
            &"a ".repeat(MAX_QUERY_BYTES),
            &"a ".repeat(40),
        ] {
            assert!(Query::parse(s).is_err(), "{s:?}");
        }
    }

    fn corpus() -> (Arc<MemFs>, Index) {
        let fs = Arc::new(MemFs::new());
        fs.create_dir_all(Path::new("/v/proj/sub")).unwrap();
        let files: &[(&str, &str)] = &[
            (
                "a.md",
                "---\ntype: idea\ntopics: [rust, db]\ncreated: 2026-01-10\n---\n# Alpha note\nThe quick brown fox.\n- [ ] todo item\n",
            ),
            (
                "b.md",
                "---\ntype: idea\ntopics: [rust]\ncreated: 2026-03-01\n---\n# Beta\nA quick fox, but not brown.\nSee [[Alpha note]].\n",
            ),
            (
                "proj/c.md",
                "---\ntype: log\ncreated: 2025-12-31\n---\n# Gamma quick\nnothing here\n[a](../a.md)\n",
            ),
            ("proj/sub/d.md", "Straße and Ärger. quick\n"),
            ("e.md", "no frontmatter, only fox text\n"),
        ];
        for (p, t) in files {
            fs.write(&Path::new("/v").join(p), t.as_bytes());
        }
        let i = Index::build("/v", fs.clone());
        (fs, i)
    }

    fn q(i: &Index, s: &str) -> Vec<String> {
        let r = search(&i.snapshot(), &Query::parse(s).unwrap(), 50);
        assert_eq!(r.total, r.hits.len());
        let mut v: Vec<String> = r.hits.iter().map(|h| h.path.as_str().to_owned()).collect();
        v.sort();
        v
    }

    #[test]
    fn evaluation_table() {
        let (_fs, i) = corpus();
        let cases: &[(&str, &[&str])] = &[
            ("quick", &["a.md", "b.md", "proj/c.md", "proj/sub/d.md"]),
            ("quick fox", &["a.md", "b.md"]),
            ("quick -brown", &["proj/c.md", "proj/sub/d.md"]),
            ("-quick", &["e.md"]),
            ("type:idea", &["a.md", "b.md"]),
            ("type:IDEA topic:db", &["a.md"]),
            ("topic:rust topic:db", &["a.md"]),
            ("topic:rust -topic:db", &["b.md"]),
            ("folder:proj", &["proj/c.md", "proj/sub/d.md"]),
            ("folder:proj/sub", &["proj/sub/d.md"]),
            ("folder:PROJ -type:log", &["proj/sub/d.md"]),
            ("created:>=2026-01-01", &["a.md", "b.md"]),
            ("created:<2026-01-01", &["proj/c.md"]),
            ("created:2026-01-10", &["a.md"]),
            ("after:2026-01-10", &["b.md"]),
            ("before:2026-03-01 created:>=2026-01-01", &["a.md"]),
            ("has:tasks", &["a.md"]),
            ("links:a.md", &["proj/c.md"]),
            ("links:proj/c.md", &[]),
            ("\"brown fox\"", &["a.md"]),
            ("\"quick brown\" fox", &["a.md"]),
            (
                "-\"quick brown\" quick",
                &["b.md", "proj/c.md", "proj/sub/d.md"],
            ),
            ("\"fox, but\"", &["b.md"]),
            ("re:/qu.ck\\s+b/", &["a.md"]),
            ("re:/QUICK/ -re:/brown/", &["proj/c.md", "proj/sub/d.md"]),
            ("re:/stra(ß|ss)e/ ärger", &["proj/sub/d.md"]),
            ("STRASSE", &[]),
            ("straße", &["proj/sub/d.md"]),
            ("nonexistentterm", &[]),
            ("type:nothing quick", &[]),
        ];
        for (s, want) in cases {
            assert_eq!(&q(&i, s), want, "{s}");
        }
        assert_eq!(q(&i, "").len(), 5, "empty query lists everything");
    }

    #[test]
    fn links_to_note_found_via_wiki_and_markdown() {
        let (_fs, i) = corpus();
        // b.md has [[Alpha note]]: no stem or frontmatter title matches, so no link.
        assert_eq!(q(&i, "links:a.md"), ["proj/c.md"]);
    }

    #[test]
    fn ranking_title_heading_body_then_mtime() {
        let fs = Arc::new(MemFs::new());
        fs.create_dir_all(Path::new("/v")).unwrap();
        // Written in this order, so mtime ascending: body, body_new, heading, title.
        fs.write(Path::new("/v/body.md"), b"x\nzebra here\n");
        fs.write(Path::new("/v/head.md"), b"# Zebra crossing\ntext\n");
        fs.write(Path::new("/v/title.md"), b"---\ntitle: Zebra\n---\ntext\n");
        fs.write(Path::new("/v/body_new.md"), b"zebra again\n");
        let i = Index::build("/v", fs);
        let r = search(&i.snapshot(), &Query::parse("zebra").unwrap(), 10);
        let order: Vec<&str> = r.hits.iter().map(|h| h.path.as_str()).collect();
        assert_eq!(order, ["title.md", "head.md", "body_new.md", "body.md"]);
        let r = search(&i.snapshot(), &Query::parse("zebra").unwrap(), 2);
        assert_eq!(r.total, 4);
        assert_eq!(r.hits.len(), 2);
        assert_eq!(r.hits[0].path.as_str(), "title.md");
        let r0 = search(&i.snapshot(), &Query::parse("zebra").unwrap(), 0);
        assert_eq!((r0.total, r0.hits.len()), (4, 0));
    }

    #[test]
    fn hit_line_and_snippet() {
        let (_fs, i) = corpus();
        let r = search(&i.snapshot(), &Query::parse("fox").unwrap(), 10);
        let h = |p: &str| {
            r.hits
                .iter()
                .find(|h| h.path.as_str() == p)
                .unwrap()
                .clone()
        };
        // a.md: 5 lines of frontmatter, heading on 6, text on 7.
        let a = h("a.md");
        assert_eq!(a.line, 7);
        assert_eq!(a.snippet, "The quick brown fox.");
        assert_eq!(a.type_.as_deref(), Some("idea"));
        assert_eq!(a.topics, ["rust", "db"]);
        assert_eq!(a.title, "Alpha note");
        assert_eq!(h("e.md").line, 1);
        // Original case is kept in the snippet.
        let r = search(&i.snapshot(), &Query::parse("ärger").unwrap(), 10);
        assert_eq!(r.hits[0].snippet, "Straße and Ärger. quick");
        // Facet-only: no body match, first non-empty body line.
        let r = search(&i.snapshot(), &Query::parse("type:log").unwrap(), 10);
        assert_eq!(
            (r.hits[0].line, r.hits[0].snippet.as_str()),
            (0, "# Gamma quick")
        );
    }

    #[test]
    fn snippet_is_short_and_single_line() {
        let fs = Arc::new(MemFs::new());
        fs.create_dir_all(Path::new("/v")).unwrap();
        let long = format!("{} needle {}\r\nnext", "ä".repeat(300), "ö".repeat(300));
        fs.write(Path::new("/v/l.md"), long.as_bytes());
        let i = Index::build("/v", fs);
        let r = search(&i.snapshot(), &Query::parse("needle").unwrap(), 5);
        let s = &r.hits[0].snippet;
        assert!(s.chars().count() <= SNIPPET_CHARS, "{}", s.chars().count());
        assert!(s.contains("needle") && !s.contains(['\n', '\r']));
    }

    #[test]
    fn regex_cap_flags_partial() {
        let (_fs, i) = corpus();
        let snap = i.snapshot();
        let query = Query::parse("re:/quick/").unwrap();
        let r = search_with(&snap, &query, 10, Duration::ZERO);
        assert!(r.partial);
        assert_eq!(r.total, 0);
        let r = search_with(&snap, &query, 10, Duration::from_secs(5));
        assert!(!r.partial);
        assert_eq!(r.total, 4);
        // Without a regex the cap is irrelevant.
        let r = search_with(&snap, &Query::parse("quick").unwrap(), 10, Duration::ZERO);
        assert!(!r.partial);
        assert_eq!(r.total, 4);
    }

    #[test]
    fn set_operations() {
        assert_eq!(intersect(&[1, 3, 5, 7], &[3, 4, 5]), [3, 5]);
        let big: Vec<u32> = (0..1000).collect();
        assert_eq!(intersect(&[5, 2000], &big), [5]);
        assert_eq!(subtract(&[1, 2, 3, 4], &[2, 4, 9]), [1, 3]);
        assert_eq!(subtract(&big, &[3]).len(), 999);
        assert_eq!(subtract(&[], &[1]), [] as [u32; 0]);
    }

    #[test]
    fn find_word_boundaries() {
        assert_eq!(find_word("concatenate cat", "cat"), Some(12));
        assert_eq!(find_word("cat", "cat"), Some(0));
        assert_eq!(find_word("äcat cat", "cat"), Some(6));
        assert_eq!(find_word("cats", "cat"), None);
    }
}
