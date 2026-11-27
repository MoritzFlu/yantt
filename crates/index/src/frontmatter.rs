//! YAML frontmatter parsing with budgets. Never panics; invalid YAML yields default
//! metadata plus an error message.

use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_saphyr::options::{DuplicateKeyPolicy, Options};
use std::collections::BTreeMap;
use std::fmt;
use std::ops::Range;

/// Maximum size of the frontmatter block in bytes.
pub const MAX_BYTES: usize = 64 * 1024;

/// Calendar date parsed from a `YYYY-MM-DD` prefix.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date {
    /// Year.
    pub y: i32,
    /// Month 1-12.
    pub m: u8,
    /// Day 1-31 (checked against the month length).
    pub d: u8,
}

impl Date {
    /// Parses `YYYY-MM-DD`, ignoring anything after it (a time, a zone).
    pub fn parse_prefix(s: &str) -> Option<Date> {
        let s = s.trim();
        let b = s.as_bytes();
        if b.len() < 10 || b[4] != b'-' || b[7] != b'-' {
            return None;
        }
        if !b[..10]
            .iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
        {
            return None;
        }
        if b.len() > 10 && !matches!(b[10], b'T' | b't' | b' ') {
            return None;
        }
        let y: i32 = s[..4].parse().ok()?;
        let m: u8 = s[5..7].parse().ok()?;
        let d: u8 = s[8..10].parse().ok()?;
        let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
        let max = match m {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if leap => 29,
            2 => 28,
            _ => return None,
        };
        (1..=max).contains(&d).then_some(Date { y, m, d })
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.y, self.m, self.d)
    }
}

/// Metadata read from the frontmatter.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Meta {
    /// `title:` scalar.
    pub title: Option<String>,
    /// `type:` scalar.
    pub type_: Option<String>,
    /// `topics:` as a scalar (one topic) or a list of scalars.
    pub topics: Vec<String>,
    /// `created:` date.
    pub created: Option<Date>,
    /// All other top-level keys with scalar values.
    pub extra: BTreeMap<String, String>,
}

/// Result of [`parse`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frontmatter {
    /// Byte range of the block in the input, delimiters included (and the line
    /// terminator after the closing one).
    pub range: Option<Range<usize>>,
    /// Parsed metadata (default when the YAML is invalid).
    pub meta: Meta,
    /// Why the YAML could not be used.
    pub error: Option<String>,
}

/// Generic YAML value, scalars flattened to strings.
enum Yv {
    Null,
    Scalar(String),
    Seq(Vec<Yv>),
    Map(Vec<(String, Yv)>),
}

struct YvVisitor;

impl<'de> Visitor<'de> for YvVisitor {
    type Value = Yv;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any YAML value")
    }
    fn visit_unit<E>(self) -> Result<Yv, E> {
        Ok(Yv::Null)
    }
    fn visit_none<E>(self) -> Result<Yv, E> {
        Ok(Yv::Null)
    }
    fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Yv, D::Error> {
        d.deserialize_any(YvVisitor)
    }
    fn visit_bool<E>(self, v: bool) -> Result<Yv, E> {
        Ok(Yv::Scalar(v.to_string()))
    }
    fn visit_i64<E>(self, v: i64) -> Result<Yv, E> {
        Ok(Yv::Scalar(v.to_string()))
    }
    fn visit_u64<E>(self, v: u64) -> Result<Yv, E> {
        Ok(Yv::Scalar(v.to_string()))
    }
    fn visit_i128<E>(self, v: i128) -> Result<Yv, E> {
        Ok(Yv::Scalar(v.to_string()))
    }
    fn visit_u128<E>(self, v: u128) -> Result<Yv, E> {
        Ok(Yv::Scalar(v.to_string()))
    }
    fn visit_f64<E>(self, v: f64) -> Result<Yv, E> {
        Ok(Yv::Scalar(v.to_string()))
    }
    fn visit_str<E>(self, v: &str) -> Result<Yv, E> {
        Ok(Yv::Scalar(v.to_owned()))
    }
    fn visit_string<E>(self, v: String) -> Result<Yv, E> {
        Ok(Yv::Scalar(v))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Yv, A::Error> {
        let mut v = Vec::new();
        while let Some(x) = a.next_element::<Yv>()? {
            v.push(x);
        }
        Ok(Yv::Seq(v))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Yv, A::Error> {
        let mut v = Vec::new();
        while let Some((k, x)) = a.next_entry::<Yv, Yv>()? {
            let key = match k {
                Yv::Scalar(s) => s,
                _ => continue,
            };
            v.push((key, x));
        }
        Ok(Yv::Map(v))
    }
}

impl<'de> Deserialize<'de> for Yv {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Yv, D::Error> {
        d.deserialize_any(YvVisitor)
    }
}

fn options() -> Options {
    let mut o = Options::default();
    if let Some(b) = o.budget.as_mut() {
        b.max_depth = 16;
        b.max_aliases = 100;
        b.max_anchors = 100;
        b.max_events = 20_000;
        b.max_nodes = 10_000;
        b.max_total_scalar_bytes = MAX_BYTES;
        b.flow_nesting_limit = 16;
    }
    o.duplicate_keys = DuplicateKeyPolicy::LastWins;
    o
}

/// Splits off the first line of `s` at byte offset `at`; returns (line without
/// terminator, offset after the terminator).
fn line_at(s: &str, at: usize) -> (&str, usize) {
    let rest = &s[at..];
    match rest.find('\n') {
        Some(i) => (
            rest[..i].strip_suffix('\r').unwrap_or(&rest[..i]),
            at + i + 1,
        ),
        None => (rest.strip_suffix('\r').unwrap_or(rest), s.len()),
    }
}

/// Locates the frontmatter block: `---` as the first line (after an optional BOM),
/// closed by `---` or `...` on a line of its own.
fn locate(text: &str) -> Option<(Range<usize>, Range<usize>)> {
    let start = if text.starts_with('\u{feff}') { 3 } else { 0 };
    let (first, mut pos) = line_at(text, start);
    if first.trim_end() != "---" || start == text.len() {
        return None;
    }
    let body_start = pos;
    while pos < text.len() {
        let line_start = pos;
        let (line, next) = line_at(text, pos);
        if matches!(line.trim_end(), "---" | "...") {
            return Some((start..next, body_start..line_start));
        }
        pos = next;
    }
    None
}

/// Parses the frontmatter of `text` (BOM allowed). Never panics.
pub fn parse(text: &str) -> Frontmatter {
    let Some((range, inner)) = locate(text) else {
        return Frontmatter::default();
    };
    let mut fm = Frontmatter {
        range: Some(range.clone()),
        ..Frontmatter::default()
    };
    if range.len() > MAX_BYTES {
        fm.error = Some(format!("frontmatter exceeds {MAX_BYTES} bytes"));
        return fm;
    }
    let yaml = &text[inner];
    if yaml.trim().is_empty() {
        return fm;
    }
    match serde_saphyr::from_str_with_options::<Yv>(yaml, options()) {
        Ok(v) => match meta_from(v) {
            Ok(m) => fm.meta = m,
            Err(e) => fm.error = Some(e),
        },
        Err(e) => fm.error = Some(first_line(&e.to_string())),
    }
    fm
}

fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or("invalid YAML").trim().to_owned()
}

fn meta_from(v: Yv) -> Result<Meta, String> {
    let entries = match v {
        Yv::Null => return Ok(Meta::default()),
        Yv::Map(m) => m,
        _ => return Err("frontmatter is not a mapping".into()),
    };
    // Last duplicate wins.
    let mut map: BTreeMap<String, Yv> = BTreeMap::new();
    for (k, x) in entries {
        map.insert(k, x);
    }
    let mut meta = Meta::default();
    for (k, x) in map {
        match (k.as_str(), x) {
            ("title", Yv::Scalar(s)) => meta.title = non_empty(s),
            ("type", Yv::Scalar(s)) => meta.type_ = non_empty(s),
            ("created", Yv::Scalar(s)) => meta.created = Date::parse_prefix(&s),
            ("topics", Yv::Scalar(s)) => meta.topics.extend(non_empty(s)),
            ("topics", Yv::Seq(items)) => {
                for i in items {
                    if let Yv::Scalar(s) = i {
                        meta.topics.extend(non_empty(s));
                    }
                }
            }
            (_, Yv::Scalar(s)) => {
                meta.extra.insert(k, s);
            }
            _ => {}
        }
    }
    Ok(meta)
}

fn non_empty(s: String) -> Option<String> {
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Frontmatter {
        parse(s)
    }

    #[test]
    fn no_frontmatter() {
        for s in [
            "",
            "hello\n",
            "\n---\na: b\n---\n",
            " ---\na: b\n---\n",
            "---",
            "---\n",
        ] {
            let f = p(s);
            assert_eq!(f, Frontmatter::default(), "{s:?}");
        }
    }

    #[test]
    fn unclosed_is_none() {
        assert_eq!(p("---\ntitle: x\nbody\n").range, None);
    }

    #[test]
    fn basic_and_range() {
        let s = "---\ntitle: Hello\ntype: idea\ntopics: [a, b]\ncreated: 2026-03-04\nowner: me\n---\nbody\n";
        let f = p(s);
        assert!(f.error.is_none(), "{:?}", f.error);
        assert_eq!(&s[f.range.clone().unwrap()], &s[..s.len() - 5]);
        assert_eq!(f.meta.title.as_deref(), Some("Hello"));
        assert_eq!(f.meta.type_.as_deref(), Some("idea"));
        assert_eq!(f.meta.topics, ["a", "b"]);
        assert_eq!(
            f.meta.created,
            Some(Date {
                y: 2026,
                m: 3,
                d: 4
            })
        );
        assert_eq!(f.meta.extra.get("owner").map(String::as_str), Some("me"));
    }

    #[test]
    fn bom_and_crlf() {
        let s = "\u{feff}---\r\ntitle: T\r\ntopics:\r\n  - x\r\n  - yy\r\n---\r\nbody";
        let f = p(s);
        assert!(f.error.is_none(), "{:?}", f.error);
        assert_eq!(f.meta.title.as_deref(), Some("T"));
        assert_eq!(f.meta.topics, ["x", "yy"]);
        let r = f.range.unwrap();
        assert_eq!(&s[r.end..], "body");
        assert_eq!(r.start, 3);
    }

    #[test]
    fn dots_closer() {
        let f = p("---\ntype: a\n...\nrest");
        assert_eq!(f.meta.type_.as_deref(), Some("a"));
        assert!(f.range.is_some());
    }

    #[test]
    fn empty_frontmatter() {
        for s in ["---\n---\nbody", "---\n\n  \n---\nbody"] {
            let f = p(s);
            assert!(f.range.is_some(), "{s:?}");
            assert_eq!(f.meta, Meta::default());
            assert!(f.error.is_none());
        }
    }

    #[test]
    fn invalid_yaml() {
        for s in [
            "---\na: [unclosed\n---\n",
            "---\n: : :\n  - x\n\t bad\n---\n",
            "---\n- just\n- a list\n---\n",
            "---\njust a scalar\n---\n",
        ] {
            let f = p(s);
            assert!(f.range.is_some(), "{s:?}");
            assert!(f.error.is_some(), "{s:?}");
            assert_eq!(f.meta, Meta::default());
        }
    }

    #[test]
    fn duplicate_keys_never_panic() {
        let f = p("---\ntype: a\ntype: b\n---\n");
        assert!(f.range.is_some());
        if f.error.is_none() {
            assert_eq!(f.meta.type_.as_deref(), Some("b"));
        }
    }

    #[test]
    fn topics_forms() {
        let t = |s: &str| p(s).meta.topics;
        assert_eq!(t("---\ntopics: solo\n---\n"), ["solo"]);
        assert_eq!(t("---\ntopics: [a, 'b c']\n---\n"), ["a", "b c"]);
        assert_eq!(
            t("---\ntopics:\n  - a\n  - 2\n  - [n]\n  - {k: v}\n  - true\n---\n"),
            ["a", "2", "true"]
        );
        assert!(t("---\ntopics: {a: b}\n---\n").is_empty());
        assert!(t("---\ntopics:\n---\n").is_empty());
        assert!(t("---\ntopics: \"\"\n---\n").is_empty());
    }

    #[test]
    fn date_forms() {
        let d = |s: &str| p(&format!("---\ncreated: {s}\n---\n")).meta.created;
        let want = Some(Date {
            y: 2026,
            m: 1,
            d: 31,
        });
        assert_eq!(d("2026-01-31"), want);
        assert_eq!(d("\"2026-01-31\""), want);
        assert_eq!(d("2026-01-31T10:20:30Z"), want);
        assert_eq!(d("2026-01-31 10:20"), want);
        assert_eq!(
            d("2024-02-29"),
            Some(Date {
                y: 2024,
                m: 2,
                d: 29
            })
        );
        for bad in [
            "2026-02-29",
            "2026-13-01",
            "2026-1-1",
            "20260131",
            "yesterday",
            "2026-01-31x",
            "2026-00-10",
        ] {
            assert_eq!(d(bad), None, "{bad}");
        }
    }

    #[test]
    fn extra_scalars_only() {
        let f = p("---\nnum: 3\nbb: true\nl: [1]\nm: {a: b}\ns: \"x y\"\nz:\n---\n");
        assert_eq!(f.meta.extra.get("num").map(String::as_str), Some("3"));
        assert_eq!(f.meta.extra.get("bb").map(String::as_str), Some("true"));
        assert_eq!(f.meta.extra.get("s").map(String::as_str), Some("x y"));
        assert!(!f.meta.extra.contains_key("l"));
        assert!(!f.meta.extra.contains_key("m"));
        assert!(!f.meta.extra.contains_key("z"));
    }

    #[test]
    fn over_budget() {
        let big = "x".repeat(MAX_BYTES);
        let s = format!("---\ntitle: {big}\n---\nbody");
        let f = p(&s);
        assert!(f.range.is_some());
        assert!(f.error.is_some());
        assert_eq!(f.meta, Meta::default());
    }

    #[test]
    fn hostile_inputs_do_not_panic() {
        let deep = format!("---\n{}\n---\n", "[".repeat(5000));
        assert!(p(&deep).error.is_some());
        let deep2 = format!("---\na: {}1{}\n---\n", "[".repeat(100), "]".repeat(100));
        assert!(p(&deep2).error.is_some());
        let mut bomb = String::from("---\na: &a [x, x, x, x, x, x, x, x, x]\n");
        for i in 0..40 {
            let prev = if i == 0 {
                "a".to_string()
            } else {
                format!("b{}", i - 1)
            };
            bomb.push_str(&format!(
                "b{i}: &b{i} [*{prev}, *{prev}, *{prev}, *{prev}]\n"
            ));
        }
        bomb.push_str("---\n");
        let _ = p(&bomb);
        let _ = p("---\n&a a: *a\n---\n");
        let _ = p("---\n!!python/object:os.system x\n---\n");
    }

    #[test]
    fn dashes_not_first_line() {
        let f = p("# Title\n---\ntype: a\n---\n");
        assert!(f.range.is_none());
        assert_eq!(f.meta, Meta::default());
    }

    #[test]
    fn unicode_values() {
        let f = p("---\ntitle: Über Straße\ntopics: [ß, 日本]\n---\n");
        assert_eq!(f.meta.title.as_deref(), Some("Über Straße"));
        assert_eq!(f.meta.topics, ["ß", "日本"]);
    }
}
