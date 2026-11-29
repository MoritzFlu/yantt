//! Fuzzy search over title, authors, year and citation key (nucleo).

use crate::model::Entry;
use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

fn haystack(e: &Entry) -> String {
    let mut h = String::new();
    h.push_str(&e.short_authors);
    h.push(' ');
    h.push_str(&e.authors.join(" "));
    h.push(' ');
    h.push_str(e.year.as_deref().unwrap_or(""));
    h.push(' ');
    h.push_str(&e.title);
    h.push(' ');
    h.push_str(&e.citekey);
    h
}

/// The best `limit` entries for `query`, best first. An empty query lists the
/// first `limit` entries in their given order.
#[must_use]
pub fn fuzzy(entries: &[Entry], query: &str, limit: usize) -> Vec<Entry> {
    if query.trim().is_empty() {
        return entries.iter().take(limit).cloned().collect();
    }
    let pattern = Pattern::parse(query.trim(), CaseMatching::Ignore, Normalization::Smart);
    let mut matcher = Matcher::new(Config::DEFAULT);
    let mut buf = Vec::new();
    let mut scored: Vec<(u32, usize)> = entries
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            let h = haystack(e);
            pattern
                .score(Utf32Str::new(&h, &mut buf), &mut matcher)
                .map(|s| (s, i))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored
        .into_iter()
        .take(limit)
        .map(|(_, i)| entries[i].clone())
        .collect()
}
