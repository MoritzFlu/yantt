//! Index entries and the immutable snapshot readers query.

use crate::extract::{Cite, Heading, Link, NoteFacts, Task, WikiLink};
use crate::frontmatter::{Date, Meta};
use std::collections::{BTreeMap, BTreeSet, HashMap};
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

/// D27: the form wiki-link names are compared in: [`norm`] with space, `-` and `_`
/// treated as the same character.
pub fn link_norm(s: &str) -> String {
    norm(s)
        .chars()
        .map(|c| if c == ' ' || c == '_' { '-' } else { c })
        .collect()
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

impl NoteEntry {
    /// Whether this is a task file: under `todos/` or with frontmatter `type: todos`.
    #[must_use]
    pub fn is_todo_file(&self) -> bool {
        self.path.as_str().starts_with("todos/")
            || self
                .meta
                .type_
                .as_deref()
                .is_some_and(|t| t.eq_ignore_ascii_case("todos"))
    }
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
    /// `in:` collection (`todos`).
    In,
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

const DICT_SHARDS: usize = 64;

type DictShard = HashMap<Box<str>, u32, FxBuild>;

/// Interned terms: word to id. Grows only. Sharded behind `Arc`s so that adding a word
/// to a copy shares all untouched shards with the snapshots still in use.
#[derive(Clone)]
pub struct TermDict {
    shards: Vec<Arc<DictShard>>,
    len: usize,
}

impl Default for TermDict {
    fn default() -> Self {
        Self {
            shards: (0..DICT_SHARDS).map(|_| Arc::default()).collect(),
            len: 0,
        }
    }
}

impl TermDict {
    fn shard_of(w: &str) -> usize {
        use std::hash::Hasher as _;
        let mut h = FxHasher::default();
        h.write(w.as_bytes());
        h.finish() as usize % DICT_SHARDS
    }

    /// Id of a word.
    pub fn get(&self, w: &str) -> Option<&u32> {
        self.shards[Self::shard_of(w)].get(w)
    }

    /// Number of words.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether there are no words.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// All words with their ids.
    pub fn iter(&self) -> impl Iterator<Item = (&Box<str>, &u32)> {
        self.shards.iter().flat_map(|s| s.iter())
    }

    /// Id of `w`, interning it when new.
    fn get_or_insert(&mut self, w: &str) -> u32 {
        let s = Self::shard_of(w);
        if let Some(&i) = self.shards[s].get(w) {
            return i;
        }
        let n = self.len as u32;
        Arc::make_mut(&mut self.shards[s]).insert(w.into(), n);
        self.len += 1;
        n
    }
}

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
        .map(|(words, _)| words.iter().map(|w| d.get_or_insert(w)).collect())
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
///
/// The derived maps are shared between consecutive snapshots wherever a change did not
/// touch them (`Arc`s per note and per term), so an incremental update costs about
/// the number of changed notes, not the size of the vault.
pub struct IndexSnap {
    /// Notes sorted by path.
    pub notes: Vec<Arc<NoteEntry>>,
    /// Path to id.
    pub by_path: Arc<HashMap<VaultPath, NoteId>>,
    /// Facet postings, ids ascending. Values are [`norm`]alised.
    pub facets: HashMap<(FacetKey, String), Vec<NoteId>>,
    /// `(created, id)` sorted, for date ranges.
    pub by_created: Vec<(Date, NoteId)>,
    /// Term ids.
    pub dict: Arc<TermDict>,
    /// Per term id: the notes with the term, ids ascending.
    post: Postings,
    /// Per note, per wiki-link: resolution (computed per snapshot, never stored in entries).
    pub resolved: Vec<Arc<[Resolution]>>,
    /// Per note: who links to it, ordered by linking note.
    pub backlinks: Vec<Arc<[Backlink]>>,
}

/// Lookup tables the incremental update needs besides the snapshot. Not published.
#[derive(Default)]
pub(crate) struct LinkAux {
    /// Normalised file stem to notes.
    by_stem: HashMap<String, Vec<NoteId>>,
    /// Normalised frontmatter title to notes.
    by_title: HashMap<String, Vec<NoteId>>,
    /// Link key (see [`link_key`]) to the notes with a wiki-link to it.
    by_target: HashMap<String, Vec<NoteId>>,
}

const POST_SHARD: usize = 16;

/// Postings per term id, in shards of [`POST_SHARD`] terms behind `Arc`s: copying the
/// table and patching a few hundred terms touches a few thousand pointers, not one per term.
#[derive(Clone, Default)]
struct Postings {
    shards: Vec<Arc<Vec<Arc<Vec<NoteId>>>>>,
    len: usize,
}

impl Postings {
    fn from_lists(lists: impl Iterator<Item = Vec<NoteId>>) -> Self {
        let mut p = Self::default();
        for l in lists {
            p.push(Arc::new(l));
        }
        p
    }

    fn push(&mut self, l: Arc<Vec<NoteId>>) {
        if self.len.is_multiple_of(POST_SHARD) {
            self.shards.push(Arc::new(Vec::with_capacity(POST_SHARD)));
        }
        let last = self.shards.last_mut().expect("shard was just added");
        Arc::make_mut(last).push(l);
        self.len += 1;
    }

    /// Adds empty lists up to `n` terms.
    fn grow(&mut self, n: usize) {
        let empty: Arc<Vec<NoteId>> = Arc::default();
        while self.len < n {
            self.push(empty.clone());
        }
    }

    fn get(&self, t: u32) -> &[NoteId] {
        let t = t as usize;
        self.shards
            .get(t / POST_SHARD)
            .and_then(|s| s.get(t % POST_SHARD))
            .map_or(&[], |l| l.as_slice())
    }

    fn set(&mut self, t: u32, list: Vec<NoteId>) {
        let t = t as usize;
        Arc::make_mut(&mut self.shards[t / POST_SHARD])[t % POST_SHARD] = Arc::new(list);
    }
}

/// Facet values of one note, sorted and unique.
fn facet_keys(n: &NoteEntry) -> Vec<(FacetKey, String)> {
    let mut v = Vec::new();
    if let Some(t) = &n.meta.type_ {
        v.push((FacetKey::Type, norm(t)));
    }
    for t in &n.meta.topics {
        v.push((FacetKey::Topic, norm(t)));
    }
    let mut dir = n.path.parent();
    while let Some(d) = dir {
        v.push((FacetKey::Folder, norm(d.as_str())));
        dir = d.parent();
    }
    if n.is_todo_file() {
        v.push((FacetKey::In, "todos".to_owned()));
    } else if !n.tasks.is_empty() {
        // Task files are kept apart from the tasks of ordinary notes.
        v.push((FacetKey::Has, "tasks".to_owned()));
    }
    v.sort();
    v.dedup();
    v
}

/// Link keys of the non-empty wiki-link targets of a note, sorted and unique.
fn target_keys(n: &NoteEntry) -> Vec<String> {
    let mut v: Vec<String> = n
        .wikilinks
        .iter()
        .filter(|w| !w.target.is_empty())
        .map(|w| link_key(&w.target))
        .collect();
    v.sort();
    v.dedup();
    v
}

/// Elements only in `old` and only in `new` (both sorted, unique).
fn diff<'a, T: Ord>(old: &'a [T], new: &'a [T]) -> (Vec<&'a T>, Vec<&'a T>) {
    let (mut rem, mut add) = (Vec::new(), Vec::new());
    let (mut i, mut j) = (0, 0);
    while i < old.len() || j < new.len() {
        match (old.get(i), new.get(j)) {
            (Some(a), Some(b)) if a == b => {
                i += 1;
                j += 1;
            }
            (Some(a), Some(b)) if a < b => {
                rem.push(a);
                i += 1;
            }
            (Some(_), Some(b)) => {
                add.push(b);
                j += 1;
            }
            (Some(a), None) => {
                rem.push(a);
                i += 1;
            }
            (None, Some(b)) => {
                add.push(b);
                j += 1;
            }
            (None, None) => break,
        }
    }
    (rem, add)
}

/// `old` without `rem` and with `add` (all sorted; `add` disjoint from `old`). Copies the
/// stretches in between with `memcpy`, so a few changes in a long list are cheap.
fn list_patch(old: &[NoteId], rem: &[NoteId], add: &[NoteId]) -> Vec<NoteId> {
    let mut out = Vec::with_capacity((old.len() + add.len()).saturating_sub(rem.len()));
    let mut cur = 0;
    let (mut r, mut a) = (0, 0);
    loop {
        match (rem.get(r), add.get(a)) {
            (None, None) => break,
            (Some(&x), y) if y.is_none_or(|&y| x < y) => {
                let pos = cur + old[cur..].partition_point(|&v| v < x);
                out.extend_from_slice(&old[cur..pos]);
                cur = pos + usize::from(old.get(pos) == Some(&x));
                r += 1;
            }
            (_, Some(&y)) => {
                let pos = cur + old[cur..].partition_point(|&v| v < y);
                out.extend_from_slice(&old[cur..pos]);
                out.push(y);
                cur = pos;
                a += 1;
            }
            (Some(_), None) => unreachable!("handled by the first arm"),
        }
    }
    out.extend_from_slice(&old[cur..]);
    out
}

fn sorted_insert(v: &mut Vec<NoteId>, id: NoteId) {
    if let Err(p) = v.binary_search(&id) {
        v.insert(p, id);
    }
}

fn sorted_remove(map: &mut HashMap<String, Vec<NoteId>>, key: &str, id: NoteId) {
    if let Some(v) = map.get_mut(key) {
        if let Ok(p) = v.binary_search(&id) {
            v.remove(p);
        }
        if v.is_empty() {
            map.remove(key);
        }
    }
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
        self.post.get(term_id)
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
        Self::derive_with_aux(notes, dict).0
    }

    /// [`IndexSnap::derive`] plus the tables for [`IndexSnap::update`].
    pub(crate) fn derive_with_aux(
        notes: Vec<Arc<NoteEntry>>,
        dict: Arc<TermDict>,
    ) -> (Self, LinkAux) {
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
            for k in facet_keys(n) {
                facets.entry(k).or_default().push(id);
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
        let post = Postings::from_lists(
            (0..dict.len())
                .map(|t| post_data[post_off[t] as usize..post_off[t + 1] as usize].to_vec()),
        );

        let mut aux = LinkAux::default();
        for (i, n) in notes.iter().enumerate() {
            let id = i as NoteId;
            aux.by_stem
                .entry(link_norm(stem(&n.path)))
                .or_default()
                .push(id);
            if let Some(t) = &n.meta.title {
                aux.by_title.entry(link_norm(t)).or_default().push(id);
            }
            for k in target_keys(n) {
                aux.by_target.entry(k).or_default().push(id);
            }
        }
        let mut resolved = Vec::with_capacity(notes.len());
        let mut backlinks: Vec<Vec<Backlink>> = vec![Vec::new(); notes.len()];
        for (i, n) in notes.iter().enumerate() {
            let from = i as NoteId;
            let rs = resolve_note(from, n, &aux, &notes);
            for (t, b) in contributions(from, n, &rs, &by_path) {
                backlinks[t as usize].push(b);
            }
            resolved.push(Arc::from(rs));
        }
        let snap = Self {
            notes,
            by_path: Arc::new(by_path),
            facets,
            by_created,
            dict,
            post,
            resolved,
            backlinks: backlinks.into_iter().map(Arc::from).collect(),
        };
        (snap, aux)
    }

    /// Replaces the entries at the given ids (ascending, unique; same paths, so ids and
    /// the order of notes stay) and patches every derived map for them only. The result
    /// equals [`IndexSnap::derive`] of the new note list.
    pub(crate) fn update(
        &self,
        aux: &mut LinkAux,
        dict: Arc<TermDict>,
        changes: &[(NoteId, Arc<NoteEntry>)],
    ) -> Self {
        let mut notes = self.notes.clone();
        let mut term_ch: BTreeMap<u32, (Vec<NoteId>, Vec<NoteId>)> = BTreeMap::new();
        let mut facet_ch: BTreeMap<(FacetKey, String), (Vec<NoteId>, Vec<NoteId>)> =
            BTreeMap::new();
        let mut created_ch: Vec<(NoteId, Option<Date>, Option<Date>)> = Vec::new();
        let mut title_keys: BTreeSet<String> = BTreeSet::new();
        for (id, new) in changes {
            let id = *id;
            let old = &self.notes[id as usize];
            let (rem, add) = diff(&old.terms, &new.terms);
            for t in rem {
                term_ch.entry(*t).or_default().0.push(id);
            }
            for t in add {
                term_ch.entry(*t).or_default().1.push(id);
            }
            let (ok, nk) = (facet_keys(old), facet_keys(new));
            let (rem, add) = diff(&ok, &nk);
            for k in rem {
                facet_ch.entry(k.clone()).or_default().0.push(id);
            }
            for k in add {
                facet_ch.entry(k.clone()).or_default().1.push(id);
            }
            if old.meta.created != new.meta.created {
                created_ch.push((id, old.meta.created, new.meta.created));
            }
            let (ot, nt) = (
                old.meta.title.as_deref().map(link_norm),
                new.meta.title.as_deref().map(link_norm),
            );
            if ot != nt {
                if let Some(k) = ot {
                    sorted_remove(&mut aux.by_title, &k, id);
                    title_keys.insert(k);
                }
                if let Some(k) = nt {
                    sorted_insert(aux.by_title.entry(k.clone()).or_default(), id);
                    title_keys.insert(k);
                }
            }
            let (ok, nk) = (target_keys(old), target_keys(new));
            let (rem, add) = diff(&ok, &nk);
            for k in rem {
                sorted_remove(&mut aux.by_target, k, id);
            }
            for k in add {
                sorted_insert(aux.by_target.entry(k.clone()).or_default(), id);
            }
            notes[id as usize] = new.clone();
        }

        let mut post = self.post.clone();
        post.grow(dict.len());
        for (t, (rem, add)) in term_ch {
            let list = list_patch(post.get(t), &rem, &add);
            post.set(t, list);
        }

        let mut facets = self.facets.clone();
        for (k, (rem, add)) in facet_ch {
            let old = facets.remove(&k).unwrap_or_default();
            let list = list_patch(&old, &rem, &add);
            if !list.is_empty() {
                facets.insert(k, list);
            }
        }

        let mut by_created = self.by_created.clone();
        for (id, old, new) in created_ch {
            if let Some(d) = old
                && let Ok(p) = by_created.binary_search(&(d, id))
            {
                by_created.remove(p);
            }
            if let Some(d) = new
                && let Err(p) = by_created.binary_search(&(d, id))
            {
                by_created.insert(p, (d, id));
            }
        }

        // Notes whose outgoing links must be resolved again: the changed ones and
        // those with a wiki-link to a title that appeared or disappeared.
        let mut redo: BTreeSet<NoteId> = changes.iter().map(|(i, _)| *i).collect();
        for k in &title_keys {
            redo.extend(aux.by_target.get(k).into_iter().flatten());
        }
        let mut resolved = self.resolved.clone();
        let mut backlinks = self.backlinks.clone();
        let mut old_c: Vec<(NoteId, Backlink)> = Vec::new();
        let mut new_c: BTreeMap<NoteId, Vec<Backlink>> = BTreeMap::new();
        for &r in &redo {
            let i = r as usize;
            old_c.extend(contributions(
                r,
                &self.notes[i],
                &self.resolved[i],
                &self.by_path,
            ));
            let rs = resolve_note(r, &notes[i], aux, &notes);
            for (t, b) in contributions(r, &notes[i], &rs, &self.by_path) {
                new_c.entry(t).or_default().push(b);
            }
            resolved[i] = Arc::from(rs);
        }
        let targets: BTreeSet<NoteId> = old_c
            .iter()
            .map(|(t, _)| *t)
            .chain(new_c.keys().copied())
            .collect();
        for t in targets {
            let mut v: Vec<Backlink> = backlinks[t as usize]
                .iter()
                .filter(|b| !redo.contains(&b.from))
                .copied()
                .collect();
            v.extend(new_c.remove(&t).unwrap_or_default());
            v.sort_by_key(|b| b.from); // stable: keeps the order within one note
            backlinks[t as usize] = Arc::from(v);
        }

        Self {
            notes,
            by_path: self.by_path.clone(),
            facets,
            by_created,
            dict,
            post,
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

/// Normalised form of a wiki-link target: NFC lowercase, no `.md`.
fn link_key(target: &str) -> String {
    let t = link_norm(target.trim());
    match t.strip_suffix(".md") {
        Some(s) => s.to_owned(),
        None => t,
    }
}

/// Resolutions of the wiki-links of note `from`. An empty target is the note itself.
fn resolve_note(
    from: NoteId,
    n: &NoteEntry,
    aux: &LinkAux,
    notes: &[Arc<NoteEntry>],
) -> Vec<Resolution> {
    n.wikilinks
        .iter()
        .map(|w| {
            if w.target.is_empty() {
                Resolution {
                    target: Some(from),
                    ambiguous: false,
                }
            } else {
                resolve_key(notes, aux, &link_key(&w.target))
            }
        })
        .collect()
}

/// The backlinks note `from` contributes, as (target, backlink): wiki-links first,
/// then inline links, each in document order. Self-links are not backlinks.
fn contributions(
    from: NoteId,
    n: &NoteEntry,
    res: &[Resolution],
    by_path: &HashMap<VaultPath, NoteId>,
) -> Vec<(NoteId, Backlink)> {
    let mut out = Vec::new();
    for (w, r) in n.wikilinks.iter().zip(res) {
        if let Some(t) = r.target
            && t != from
        {
            out.push((
                t,
                Backlink {
                    from,
                    line: w.line,
                    wiki: true,
                },
            ));
        }
    }
    for l in &n.links {
        if let Some(&t) = l.resolved.as_ref().and_then(|p| by_path.get(p))
            && t != from
        {
            out.push((
                t,
                Backlink {
                    from,
                    line: l.line,
                    wiki: false,
                },
            ));
        }
    }
    out
}

/// D19: a wiki-link target is a file stem (case-insensitive, NFC), also a frontmatter
/// title; a target with `/` must match the end of the path. Ambiguity picks the
/// shortest path (then the first in path order) and is flagged.
fn resolve_key(notes: &[Arc<NoteEntry>], aux: &LinkAux, t: &str) -> Resolution {
    let last = t.rsplit('/').next().unwrap_or(t);
    let mut cands: Vec<NoteId> = Vec::new();
    if t.contains('/') {
        let suffix = format!("/{t}");
        for &c in aux.by_stem.get(last).map_or(&[][..], Vec::as_slice) {
            let p = link_norm(notes[c as usize].path.as_str());
            let p = p.strip_suffix(".md").unwrap_or(&p);
            if p == t || p.ends_with(&suffix) {
                cands.push(c);
            }
        }
    } else {
        cands.extend(aux.by_stem.get(t).into_iter().flatten());
        for c in aux.by_title.get(t).into_iter().flatten() {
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
    fn path_suffix_targets_pick_the_note_among_equal_stems() {
        let s = snap(&[
            ("projects/Todo.md", "x"),
            ("home/todo.md", "y"),
            ("a/projects/todo.md", "z"),
            (
                "0.md",
                "[[home/todo]] [[Projects/TODO]] [[a/projects/todo.md]] [[todo]]",
            ),
        ]);
        // Order: 0.md=0, a/projects/todo.md=1, home/todo.md=2, projects/Todo.md=3.
        let t: Vec<_> = s.resolved[0]
            .iter()
            .map(|r| (r.target, r.ambiguous))
            .collect();
        assert_eq!(
            t,
            [
                (Some(2), false),
                (Some(3), true), // `projects/todo` also ends `a/projects/todo`: shortest wins
                (Some(1), false),
                (Some(2), true),
            ]
        );
    }

    #[test]
    fn separators_are_equivalent_in_wiki_links() {
        let s = snap(&[
            ("ebpf-notes.md", "x"),
            ("My_Note.md", "y"),
            (
                "0.md",
                "[[Ebpf Notes]] [[my note]] [[EBPF_notes.md]] [[my-NOTE]]",
            ),
        ]);
        let t: Vec<_> = s.resolved[0].iter().map(|r| r.target).collect();
        assert_eq!(t, [Some(2), Some(1), Some(2), Some(1)]);
    }

    #[test]
    fn unicode_names_resolve_across_normal_forms() {
        let s = snap(&[("Ärger.md", "x"), ("0.md", "[[A\u{308}rger]] [[ÄRGER]]")]);
        assert_eq!(s.resolved[0][0].target, Some(1));
        assert_eq!(s.resolved[0][1].target, Some(1));
    }
}
