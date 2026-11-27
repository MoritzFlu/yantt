//! Index entries and the immutable snapshot readers query.

use crate::extract::{Cite, Heading, Link, NoteFacts, Task, WikiLink};
use crate::frontmatter::{Date, Meta};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;
use unicode_normalization::UnicodeNormalization;
use yantt_core_types::{ContentHash, VaultPath};

/// Position of a note in [`IndexSnap::notes`]. Valid for one snapshot only.
pub type NoteId = u32;

/// NFC-normalised lowercase, the form used for all case-insensitive matching.
pub fn norm(s: &str) -> String {
    if s.is_ascii() {
        s.to_ascii_lowercase()
    } else {
        s.nfc().collect::<String>().to_lowercase()
    }
}

/// Longest token kept in the term index.
const MAX_TOKEN: usize = 64;

/// Word tokens of already normalised text: runs of alphanumeric characters.
pub fn tokens(lc: &str) -> impl Iterator<Item = &str> {
    lc.split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty() && t.len() <= MAX_TOKEN)
}

/// Everything the index knows about one note. Immutable once built.
#[derive(Debug)]
pub struct NoteEntry {
    /// Vault path.
    pub path: VaultPath,
    /// Hash of the file bytes this entry was built from.
    pub hash: ContentHash,
    /// Modification time (ns since the epoch) when read.
    pub mtime_ns: i128,
    /// File size in bytes.
    pub size: u64,
    /// Index generation that produced the entry.
    pub generation: u64,
    /// Frontmatter metadata.
    pub meta: Meta,
    /// Why the frontmatter was unusable.
    pub meta_error: Option<String>,
    /// Frontmatter title, first H1 or file stem.
    pub title: String,
    /// Headings.
    pub headings: Vec<Heading>,
    /// Inline links.
    pub links: Vec<Link>,
    /// Wiki-links.
    pub wikilinks: Vec<WikiLink>,
    /// Tasks.
    pub tasks: Vec<Task>,
    /// Citations.
    pub cites: Vec<Cite>,
    /// Body text (after the frontmatter), as written.
    pub text: Arc<str>,
    /// NFC + lowercase of the body. Has the same number of lines as `text`.
    pub text_lc: Arc<str>,
    /// NFC + lowercase of `title`.
    pub title_lc: Box<str>,
    /// NFC + lowercase of the heading texts, one per line.
    pub headings_lc: Box<str>,
    /// Lines of frontmatter before the body, to turn body lines into file lines.
    pub body_line_offset: u32,
    /// Sorted unique term ids (see [`TermDict`]) of the body and title.
    pub terms: Box<[u32]>,
}

/// Facet dimension.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FacetKey {
    /// `type:` value.
    Type,
    /// `topics:` value.
    Topic,
    /// Every ancestor folder of the note.
    Folder,
    /// `has:` flag (`tasks`).
    Has,
}

/// Fast non-cryptographic hasher for the term dictionary (input is local note text).
#[derive(Default)]
pub struct FxHasher(u64);

impl std::hash::Hasher for FxHasher {
    fn write(&mut self, bytes: &[u8]) {
        const K: u64 = 0x517c_c1b7_2722_0a95;
        let (chunks, rest) = bytes.as_chunks::<8>();
        for c in chunks {
            let w = u64::from_le_bytes(*c);
            self.0 = (self.0.rotate_left(5) ^ w).wrapping_mul(K);
        }
        let mut tail = 0u64;
        for &b in rest {
            tail = (tail << 8) | u64::from(b);
        }
        self.0 = (self.0.rotate_left(5) ^ tail).wrapping_mul(K);
    }
    fn finish(&self) -> u64 {
        // The multiply leaves the low bits weak; hashbrown indexes with them.
        self.0.rotate_left(26)
    }
}

/// Hasher state for [`TermDict`].
pub type FxBuild = std::hash::BuildHasherDefault<FxHasher>;

/// Interned terms: word to id. Grows only.
pub type TermDict = HashMap<Box<str>, u32, FxBuild>;

/// Word occurrences of a freshly built entry, before they are interned.
pub struct Tokens {
    /// Byte ranges of the words in the entry's `text_lc`.
    ranges: Vec<(u32, u32)>,
    /// Words of the title.
    title: Vec<String>,
}

impl Tokens {
    fn iter<'a>(&'a self, text_lc: &'a str) -> impl Iterator<Item = &'a str> {
        self.ranges
            .iter()
            .map(|&(a, b)| &text_lc[a as usize..b as usize])
            .chain(self.title.iter().map(String::as_str))
    }
}

/// Byte ranges of the [`tokens`] of `lc`.
fn token_ranges(lc: &str) -> Vec<(u32, u32)> {
    let mut out = Vec::with_capacity(lc.len() / 7);
    let mut start: Option<usize> = None;
    let mut push = |a: usize, b: usize| {
        if b - a <= MAX_TOKEN {
            out.push((a as u32, b as u32));
        }
    };
    for (i, c) in lc.char_indices() {
        match (c.is_alphanumeric(), start) {
            (true, None) => start = Some(i),
            (false, Some(a)) => {
                push(a, i);
                start = None;
            }
            _ => {}
        }
    }
    if let Some(a) = start {
        push(a, lc.len());
    }
    out
}

/// Words and entries (with chunk-local term ids) of one chunk.
type LocalChunk = (Vec<Box<str>>, Vec<(NoteEntry, Vec<u32>)>);

/// Gives every entry its sorted unique term ids, adding new words to `dict`.
///
/// Chunks of entries are interned in parallel into chunk-local dictionaries, which are
/// then merged into `dict` (a few lookups per distinct word, not per occurrence).
pub(crate) fn intern_batch(
    dict: &mut Arc<TermDict>,
    items: Vec<(NoteEntry, Tokens)>,
) -> Vec<NoteEntry> {
    use rayon::prelude::*;
    let chunk = items
        .len()
        .div_ceil(rayon::current_num_threads().max(1))
        .max(1);
    let mut chunks: Vec<Vec<(NoteEntry, Tokens)>> = Vec::new();
    let mut it = items.into_iter().peekable();
    while it.peek().is_some() {
        chunks.push(it.by_ref().take(chunk).collect());
    }
    // Local pass: word -> local id, per chunk.
    let local: Vec<LocalChunk> = chunks
        .into_par_iter()
        .map(|c| {
            let mut ids: std::collections::HashMap<Box<str>, u32, FxBuild> = Default::default();
            let mut words: Vec<Box<str>> = Vec::new();
            let out = c
                .into_iter()
                .map(|(e, t)| {
                    let v: Vec<u32> = t
                        .iter(&e.text_lc)
                        .map(|w| match ids.get(w) {
                            Some(&i) => i,
                            None => {
                                let i = words.len() as u32;
                                let b: Box<str> = w.into();
                                ids.insert(b.clone(), i);
                                words.push(b);
                                i
                            }
                        })
                        .collect();
                    (e, v)
                })
                .collect();
            (words, out)
        })
        .collect();
    // Merge the local words into the global dictionary.
    let d = Arc::make_mut(dict);
    let remaps: Vec<Vec<u32>> = local
        .iter()
        .map(|(words, _)| {
            words
                .iter()
                .map(|w| {
                    let n = d.len() as u32;
                    *d.entry(w.clone()).or_insert(n)
                })
                .collect()
        })
        .collect();
    // Rewrite to global ids.
    local
        .into_par_iter()
        .zip(remaps)
        .flat_map_iter(|((_, entries), remap)| {
            entries.into_iter().map(move |(mut e, mut ids)| {
                for i in &mut ids {
                    *i = remap[*i as usize];
                }
                ids.sort_unstable();
                ids.dedup();
                e.terms = ids.into_boxed_slice();
                e
            })
        })
        .collect()
}

/// Result of resolving one wiki-link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Resolution {
    /// Chosen target, `None` when nothing matches.
    pub target: Option<NoteId>,
    /// More than one note matched; the one with the shortest path was chosen.
    pub ambiguous: bool,
}

/// A link pointing at a note.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Backlink {
    /// Linking note.
    pub from: NoteId,
    /// 1-based line in the linking note.
    pub line: u32,
    /// Wiki-link (`true`) or inline Markdown link.
    pub wiki: bool,
}

/// Immutable view of the whole index.
pub struct IndexSnap {
    /// Notes sorted by path.
    pub notes: Vec<Arc<NoteEntry>>,
    /// Path to id.
    pub by_path: HashMap<VaultPath, NoteId>,
    /// Facet postings, ids ascending. Values are [`norm`]alised.
    pub facets: HashMap<(FacetKey, String), Vec<NoteId>>,
    /// `(created, id)` sorted, for date ranges.
    pub by_created: Vec<(Date, NoteId)>,
    /// Term ids.
    pub dict: Arc<TermDict>,
    /// Postings of all terms back to back (ids ascending within a term); see `post_off`.
    pub post_data: Vec<NoteId>,
    /// `post_data[post_off[t]..post_off[t + 1]]` are the notes with term id `t`.
    pub post_off: Vec<u32>,
    /// Per note, per wiki-link: resolution (computed per snapshot, never stored in entries).
    pub resolved: Vec<Vec<Resolution>>,
    /// Per note: who links to it, ordered by linking note.
    pub backlinks: Vec<Vec<Backlink>>,
}

impl IndexSnap {
    /// Empty snapshot.
    pub fn empty() -> Self {
        Self::derive(Vec::new(), Arc::new(TermDict::default()))
    }

    /// Notes with the given term (already [`norm`]alised).
    pub fn term(&self, t: &str) -> &[NoteId] {
        self.dict.get(t).map_or(&[], |&i| self.postings(i))
    }

    fn postings(&self, term_id: u32) -> &[NoteId] {
        let t = term_id as usize;
        &self.post_data[self.post_off[t] as usize..self.post_off[t + 1] as usize]
    }

    /// Notes with a facet value (value is normalised here).
    pub fn facet(&self, key: FacetKey, value: &str) -> &[NoteId] {
        self.facets
            .get(&(key, norm(value)))
            .map_or(&[], Vec::as_slice)
    }

    /// Looks up a note by path.
    pub fn get(&self, p: &VaultPath) -> Option<&Arc<NoteEntry>> {
        self.by_path.get(p).map(|&i| &self.notes[i as usize])
    }

    /// Builds all derived maps from `notes` (sorted by path).
    pub fn derive(notes: Vec<Arc<NoteEntry>>, dict: Arc<TermDict>) -> Self {
        let by_path: HashMap<VaultPath, NoteId> = notes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.path.clone(), i as NoteId))
            .collect();

        let mut facets: HashMap<(FacetKey, String), Vec<NoteId>> = HashMap::new();
        let mut by_created = Vec::new();
        let mut post_off = vec![0u32; dict.len() + 1];
        for (i, n) in notes.iter().enumerate() {
            let id = i as NoteId;
            let mut add = |k: FacetKey, v: String| {
                let l = facets.entry((k, v)).or_default();
                if l.last() != Some(&id) {
                    l.push(id);
                }
            };
            if let Some(t) = &n.meta.type_ {
                add(FacetKey::Type, norm(t));
            }
            for t in &n.meta.topics {
                add(FacetKey::Topic, norm(t));
            }
            let mut dir = n.path.parent();
            while let Some(d) = dir {
                add(FacetKey::Folder, norm(d.as_str()));
                dir = d.parent();
            }
            if !n.tasks.is_empty() {
                add(FacetKey::Has, "tasks".to_owned());
            }
            if let Some(d) = n.meta.created {
                by_created.push((d, id));
            }
            for &t in n.terms.iter() {
                post_off[t as usize + 1] += 1;
            }
        }
        by_created.sort_unstable();
        for t in 0..dict.len() {
            post_off[t + 1] += post_off[t];
        }
        let mut post_data = vec![0 as NoteId; post_off[dict.len()] as usize];
        let mut fill = post_off.clone();
        for (i, n) in notes.iter().enumerate() {
            for &t in n.terms.iter() {
                post_data[fill[t as usize] as usize] = i as NoteId;
                fill[t as usize] += 1;
            }
        }

        let (resolved, backlinks) = resolve_links(&notes, &by_path);
        Self {
            notes,
            by_path,
            facets,
            by_created,
            dict,
            post_data,
            post_off,
            resolved,
            backlinks,
        }
    }

    /// Canonical text of everything in the snapshot except generations, for equality
    /// checks between incrementally updated and freshly built indexes.
    pub fn dump(&self) -> String {
        let mut s = String::new();
        for (i, n) in self.notes.iter().enumerate() {
            let _ = writeln!(
                s,
                "{} {} mtime={} size={}\n meta={:?} err={:?} title={:?}\n h={:?}\n l={:?}\n w={:?}\n t={:?}\n c={:?}\n off={} text={:?}\n lc={:?}\n res={:?}\n back={:?}",
                n.path.as_str(),
                n.hash,
                n.mtime_ns,
                n.size,
                n.meta,
                n.meta_error,
                n.title,
                n.headings,
                n.links,
                n.wikilinks,
                n.tasks,
                n.cites,
                n.body_line_offset,
                n.text,
                n.text_lc,
                self.resolved[i],
                self.backlinks[i],
            );
        }
        let mut f: Vec<_> = self.facets.iter().collect();
        f.sort();
        let _ = writeln!(s, "facets={f:?}");
        let _ = writeln!(s, "created={:?}", self.by_created);
        let mut t: Vec<(&str, &[NoteId])> = self
            .dict
            .iter()
            .map(|(k, &v)| (&**k, self.postings(v)))
            .filter(|(_, p)| !p.is_empty())
            .collect();
        t.sort();
        let _ = writeln!(s, "terms={t:?}");
        s
    }
}

fn stem(p: &VaultPath) -> &str {
    let n = p.file_name();
    let l = n.len();
    if l >= 3 && n.is_char_boundary(l - 3) && n[l - 3..].eq_ignore_ascii_case(".md") {
        &n[..l - 3]
    } else {
        n
    }
}

type LinkMaps = (Vec<Vec<Resolution>>, Vec<Vec<Backlink>>);

/// D19: a wiki-link target is a file stem (case-insensitive, NFC), also a frontmatter
/// title; a target with `/` must match the end of the path. Ambiguity picks the
/// shortest path (then the first in path order) and is flagged.
fn resolve_links(notes: &[Arc<NoteEntry>], by_path: &HashMap<VaultPath, NoteId>) -> LinkMaps {
    let mut by_stem: HashMap<String, Vec<NoteId>> = HashMap::new();
    let mut by_title: HashMap<String, Vec<NoteId>> = HashMap::new();
    for (i, n) in notes.iter().enumerate() {
        by_stem
            .entry(norm(stem(&n.path)))
            .or_default()
            .push(i as NoteId);
        if let Some(t) = &n.meta.title {
            by_title.entry(norm(t)).or_default().push(i as NoteId);
        }
    }
    let mut resolved = Vec::with_capacity(notes.len());
    let mut backlinks: Vec<Vec<Backlink>> = vec![Vec::new(); notes.len()];
    for (i, n) in notes.iter().enumerate() {
        let from = i as NoteId;
        let mut rs = Vec::with_capacity(n.wikilinks.len());
        for w in &n.wikilinks {
            let r = if w.target.is_empty() {
                Resolution {
                    target: Some(from),
                    ambiguous: false,
                }
            } else {
                resolve_one(notes, &by_stem, &by_title, &w.target)
            };
            if let Some(t) = r.target
                && t != from
            {
                backlinks[t as usize].push(Backlink {
                    from,
                    line: w.line,
                    wiki: true,
                });
            }
            rs.push(r);
        }
        for l in &n.links {
            if let Some(&t) = l.resolved.as_ref().and_then(|p| by_path.get(p))
                && t != from
            {
                backlinks[t as usize].push(Backlink {
                    from,
                    line: l.line,
                    wiki: false,
                });
            }
        }
        resolved.push(rs);
    }
    (resolved, backlinks)
}

fn resolve_one(
    notes: &[Arc<NoteEntry>],
    by_stem: &HashMap<String, Vec<NoteId>>,
    by_title: &HashMap<String, Vec<NoteId>>,
    target: &str,
) -> Resolution {
    let t = norm(target.trim());
    let t = t.strip_suffix(".md").unwrap_or(&t);
    let last = t.rsplit('/').next().unwrap_or(t);
    let mut cands: Vec<NoteId> = Vec::new();
    if t.contains('/') {
        let suffix = format!("/{t}");
        for &c in by_stem.get(last).map_or(&[][..], Vec::as_slice) {
            let p = norm(notes[c as usize].path.as_str());
            let p = p.strip_suffix(".md").unwrap_or(&p);
            if p == t || p.ends_with(&suffix) {
                cands.push(c);
            }
        }
    } else {
        cands.extend(by_stem.get(t).into_iter().flatten());
        for c in by_title.get(t).into_iter().flatten() {
            if !cands.contains(c) {
                cands.push(*c);
            }
        }
    }
    let best = cands
        .iter()
        .copied()
        .min_by_key(|&c| (notes[c as usize].path.as_str().len(), c));
    Resolution {
        target: best,
        ambiguous: cands.len() > 1,
    }
}

/// Builds an entry (without term ids) and its word occurrences.
pub(crate) fn make_entry(
    path: VaultPath,
    bytes: &[u8],
    mtime_ns: i128,
    extractors: &crate::extract::Extractors,
) -> (NoteEntry, Tokens) {
    let raw = String::from_utf8_lossy(bytes);
    let note = crate::note::ParsedNote::new(path.clone(), &raw);
    let facts: NoteFacts = extractors.run(&note);
    let body = note.body();
    let text_lc = norm(body);
    let title_lc = norm(&facts.title);
    let toks = Tokens {
        ranges: token_ranges(&text_lc),
        title: tokens(&title_lc).map(str::to_owned).collect(),
    };
    let headings_lc = facts
        .headings
        .iter()
        .map(|h| norm(&h.text))
        .collect::<Vec<_>>()
        .join("\n");
    let body_line_offset = note.text[..note.body_start].matches('\n').count() as u32;
    let entry = NoteEntry {
        path,
        hash: ContentHash::of(bytes),
        mtime_ns,
        size: bytes.len() as u64,
        generation: 0,
        meta: note.frontmatter.meta.clone(),
        meta_error: note.frontmatter.error.clone(),
        title: facts.title,
        headings: facts.headings,
        links: facts.links,
        wikilinks: facts.wikilinks,
        tasks: facts.tasks,
        cites: facts.cites,
        text: Arc::from(body),
        text_lc: Arc::from(text_lc),
        title_lc: title_lc.into(),
        headings_lc: headings_lc.into(),
        body_line_offset,
        terms: Box::new([]),
    };
    (entry, toks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::Extractors;

    fn snap(files: &[(&str, &str)]) -> IndexSnap {
        let ex = Extractors::default();
        let mut dict = Arc::new(TermDict::default());
        let mut files = files.to_vec();
        files.sort();
        let items = files
            .into_iter()
            .map(|(p, t)| make_entry(VaultPath::from_rel(p).unwrap(), t.as_bytes(), 0, &ex))
            .collect();
        let notes = intern_batch(&mut dict, items)
            .into_iter()
            .map(Arc::new)
            .collect();
        IndexSnap::derive(notes, dict)
    }

    #[test]
    fn norm_and_tokens() {
        assert_eq!(norm("ÄÖ Straße"), "äö straße");
        // NFD input equals NFC input after normalisation.
        assert_eq!(norm("A\u{308}"), norm("Ä"));
        let t: Vec<_> = tokens("foo-bar_baz, 日本語 x1.2").collect();
        assert_eq!(t, ["foo", "bar", "baz", "日本語", "x1", "2"]);
        assert_eq!(tokens(&"a".repeat(65)).count(), 0);
    }

    #[test]
    fn facets_terms_and_line_offset() {
        let s = snap(&[
            (
                "a/b/n1.md",
                "---\ntype: Idea\ntopics: [X, y]\ncreated: 2026-01-02\n---\nHello World\n- [ ] t\n",
            ),
            ("top.md", "# Title Words\nhello\n"),
        ]);
        assert_eq!(s.facet(FacetKey::Type, "idea"), [0]);
        assert_eq!(s.facet(FacetKey::Topic, "X"), [0]);
        assert_eq!(s.facet(FacetKey::Folder, "a"), [0]);
        assert_eq!(s.facet(FacetKey::Folder, "A/B"), [0]);
        assert_eq!(s.facet(FacetKey::Has, "tasks"), [0]);
        assert_eq!(
            s.by_created,
            [(
                Date {
                    y: 2026,
                    m: 1,
                    d: 2
                },
                0
            )]
        );
        assert_eq!(s.term("hello"), [0, 1]);
        assert_eq!(s.term("words"), [1]);
        assert_eq!(s.term("idea"), [] as [NoteId; 0]);
        assert_eq!(s.notes[0].body_line_offset, 5);
        assert_eq!(s.notes[1].body_line_offset, 0);
        assert_eq!(
            s.get(&VaultPath::from_rel("top.md").unwrap())
                .unwrap()
                .title,
            "Title Words"
        );
    }

    #[test]
    fn wikilink_resolution_and_backlinks() {
        let s = snap(&[
            ("a/Note.md", "[[note]] [[Other]] [[#self]] [[nothing]]"),
            (
                "b/deeper/note.md",
                "---\ntitle: Fancy\n---\n[[Fancy]] [md](../../a/Note.md)",
            ),
            ("other.md", "[[b/deeper/note]] [[deeper/Note]] [[a/note]]"),
        ]);
        // Order: a/Note.md=0, b/deeper/note.md=1, other.md=2.
        let r = &s.resolved[0];
        assert_eq!(
            r[0],
            Resolution {
                target: Some(0),
                ambiguous: true
            },
            "shortest path wins"
        );
        assert_eq!(
            r[1],
            Resolution {
                target: Some(2),
                ambiguous: false
            }
        );
        assert_eq!(
            r[2],
            Resolution {
                target: Some(0),
                ambiguous: false
            }
        );
        assert_eq!(
            r[3],
            Resolution {
                target: None,
                ambiguous: false
            }
        );
        assert_eq!(s.resolved[1][0].target, Some(1), "title match");
        let r2 = &s.resolved[2];
        assert_eq!(
            r2[0],
            Resolution {
                target: Some(1),
                ambiguous: false
            }
        );
        assert_eq!(
            r2[1],
            Resolution {
                target: Some(1),
                ambiguous: false
            }
        );
        assert_eq!(
            r2[2],
            Resolution {
                target: Some(0),
                ambiguous: false
            }
        );
        let from: Vec<_> = s.backlinks[0].iter().map(|b| (b.from, b.wiki)).collect();
        assert_eq!(from, [(1, false), (2, true)]);
        assert_eq!(
            s.backlinks[2].iter().map(|b| b.from).collect::<Vec<_>>(),
            [0]
        );
    }

    #[test]
    fn unicode_names_resolve_across_normal_forms() {
        let s = snap(&[("Ärger.md", "x"), ("0.md", "[[A\u{308}rger]] [[ÄRGER]]")]);
        assert_eq!(s.resolved[0][0].target, Some(1));
        assert_eq!(s.resolved[0][1].target, Some(1));
    }
}
