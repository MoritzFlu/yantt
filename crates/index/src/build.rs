//! The index handle: parallel cold build, hash-guarded incremental updates and
//! generation-guarded rescans.

use crate::extract::Extractors;
use crate::store::{
    IndexSnap, LinkAux, NoteEntry, NoteId, TermDict, Tokens, intern_batch, make_entry,
};
use arc_swap::ArcSwap;
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use yantt_core_types::{ContentHash, VaultPath};
use yantt_vault::fs::{DISPLACED_PREFIX, Fs, TMP_PREFIX};

/// Directory nesting limit of the walk (symlink loops).
const MAX_DEPTH: usize = 40;

/// A hint that the files at `path` (or below it) may have changed.
///
/// Events are only hints: every one is resolved against what is on disk when it is
/// applied, so order and duplicates do not matter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IndexEvent {
    /// A file (or a directory tree) was created or modified.
    Changed(VaultPath),
    /// A file (or a directory tree) was removed.
    Removed(VaultPath),
    /// A file was renamed.
    Renamed {
        /// Old path.
        from: VaultPath,
        /// New path.
        to: VaultPath,
    },
    /// A directory was renamed.
    DirRenamed {
        /// Old path.
        from: VaultPath,
        /// New path.
        to: VaultPath,
    },
    /// The watcher lost events: walk everything.
    Rescan,
}

/// Whether the file name is one the index looks at.
fn name_indexable(name: &str) -> bool {
    name.len() >= 3
        && name.is_char_boundary(name.len() - 3)
        && name[name.len() - 3..].eq_ignore_ascii_case(".md")
        && !name.starts_with('.')
        && !name.starts_with(TMP_PREFIX)
        && !name.starts_with(DISPLACED_PREFIX)
}

fn dir_name_allowed(name: &str) -> bool {
    !name.starts_with('.') && name != "node_modules"
}

/// Whether `p` is a note the index should hold: `.md`, no hidden or `node_modules`
/// component, no temp or displaced file.
pub fn indexable(p: &VaultPath) -> bool {
    let mut it = p.as_str().rsplit('/');
    let name = it.next().unwrap_or("");
    name_indexable(name) && it.all(dir_name_allowed)
}

fn dir_indexable(p: &VaultPath) -> bool {
    p.as_str().split('/').all(dir_name_allowed)
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

/// All indexable files below `rel` ("" is the root), in parallel.
fn walk(fs: &dyn Fs, root: &Path, rel: &str, depth: usize) -> Vec<VaultPath> {
    if depth > MAX_DEPTH {
        return Vec::new();
    }
    let abs = if rel.is_empty() {
        root.to_path_buf()
    } else {
        root.join(rel)
    };
    let Ok(entries) = fs.list(&abs) else {
        return Vec::new();
    };
    entries
        .par_iter()
        .flat_map_iter(|e| {
            if e.is_dir {
                if !dir_name_allowed(&e.name) {
                    return Vec::new();
                }
                walk(fs, root, &join(rel, &e.name), depth + 1)
            } else if name_indexable(&e.name) {
                VaultPath::from_rel(&join(rel, &e.name))
                    .into_iter()
                    .collect()
            } else {
                Vec::new()
            }
        })
        .collect()
}

/// A freshly built entry plus its tokens, not yet interned.
struct Loaded {
    entry: NoteEntry,
    tokens: Tokens,
}

enum Load {
    /// Not a file any more (or outside the vault): drop the entry.
    Gone,
    /// Unreadable for now: keep whatever is there.
    Skip,
    /// Same bytes as the existing entry; carries the current mtime.
    Same(i128),
    New(Box<Loaded>),
}

fn load(
    fs: &dyn Fs,
    root: &Path,
    p: &VaultPath,
    existing: Option<&Arc<NoteEntry>>,
    ex: &Extractors,
) -> Load {
    let Ok(abs) = fs.guard(root, p) else {
        return Load::Gone;
    };
    let bytes = match fs.read(&abs) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => return Load::Gone,
        Err(_) if !fs.exists(&abs) || fs.list(&abs).is_ok() => return Load::Gone,
        Err(_) => return Load::Skip,
    };
    let mtime = fs.stat(&abs).map_or(0, |s| s.mtime_ns);
    if existing.is_some_and(|e| e.hash == ContentHash::of(&bytes)) {
        return Load::Same(mtime);
    }
    let (entry, tokens) = make_entry(p.clone(), &bytes, mtime, ex);
    Load::New(Box::new(Loaded { entry, tokens }))
}

#[derive(Default)]
struct State {
    entries: BTreeMap<VaultPath, Arc<NoteEntry>>,
    dict: Arc<TermDict>,
    generation: u64,
    scans_in_flight: usize,
    /// Generation of removals made while a rescan was running.
    tombstones: HashMap<VaultPath, u64>,
    /// Link tables matching the published snapshot (`None` before the first one).
    aux: Option<LinkAux>,
    /// Entries replaced since the last snapshot (same path, new content).
    touched: Vec<VaultPath>,
    /// Paths were added or removed since the last snapshot.
    structural: bool,
}

impl State {
    /// Interns a batch of new entries and stamps them with the current generation.
    fn intern(&mut self, loaded: Vec<(VaultPath, Loaded)>) -> Vec<(VaultPath, Arc<NoteEntry>)> {
        let (paths, items): (Vec<_>, Vec<_>) = loaded
            .into_iter()
            .map(|(p, l)| (p, (l.entry, l.tokens)))
            .unzip();
        let generation = self.generation;
        let entries = intern_batch(&mut self.dict, items);
        paths
            .into_iter()
            .zip(entries)
            .map(|(p, mut e)| {
                e.generation = generation;
                (p, Arc::new(e))
            })
            .collect()
    }

    /// Sets the entry of `p`, remembering what kind of change it is.
    fn put(&mut self, p: VaultPath, e: Arc<NoteEntry>) {
        if self.entries.insert(p.clone(), e).is_some() {
            self.touched.push(p);
        } else {
            self.structural = true;
        }
    }

    /// Whether `p` or a folder above it was hinted or removed after generation `start`.
    fn tombstoned(&self, p: &VaultPath, start: u64) -> bool {
        if self.tombstones.is_empty() {
            return false;
        }
        let mut cur = Some(p.clone());
        while let Some(c) = cur {
            if self.tombstones.get(&c).is_some_and(|&g| g > start) {
                return true;
            }
            cur = c.parent();
        }
        false
    }

    /// Drops the entry of `p` (no tombstone).
    fn remove_entry(&mut self, p: &VaultPath) -> bool {
        let had = self.entries.remove(p).is_some();
        self.structural |= had;
        had
    }

    fn remove(&mut self, p: &VaultPath) -> bool {
        let had = self.entries.remove(p).is_some();
        self.structural |= had;
        if self.scans_in_flight > 0 {
            self.tombstones.insert(p.clone(), self.generation);
        }
        had
    }

    /// The snapshot for the current entries: `prev` patched for the touched entries when
    /// only contents changed, otherwise derived from scratch.
    fn snapshot(&mut self, prev: &IndexSnap) -> IndexSnap {
        let mut touched = std::mem::take(&mut self.touched);
        let structural = std::mem::take(&mut self.structural);
        if !structural
            && self.entries.len() == prev.notes.len()
            && touched.len() * 4 <= prev.notes.len()
            && let Some(aux) = self.aux.as_mut()
        {
            touched.sort();
            touched.dedup();
            let changes: Option<Vec<(NoteId, Arc<NoteEntry>)>> = touched
                .iter()
                .map(|p| Some((*prev.by_path.get(p)?, self.entries.get(p)?.clone())))
                .collect();
            if let Some(mut changes) = changes {
                changes.sort_by_key(|(i, _)| *i);
                changes.retain(|(i, e)| !Arc::ptr_eq(&prev.notes[*i as usize], e));
                return prev.update(aux, self.dict.clone(), &changes);
            }
        }
        let (snap, aux) =
            IndexSnap::derive_with_aux(self.entries.values().cloned().collect(), self.dict.clone());
        self.aux = Some(aux);
        snap
    }

    /// Existing entries at or below `prefix`.
    fn under(&self, prefix: &VaultPath) -> Vec<VaultPath> {
        let dir = format!("{}/", prefix.as_str());
        let mut v = Vec::new();
        // String order puts "a-b" before the "a/..." block and "a0" after it.
        for k in self.entries.range(prefix.clone()..).map(|(k, _)| k) {
            if k.as_str().starts_with(&dir) {
                v.push(k.clone());
            } else if k.as_str() > dir.as_str() {
                break;
            }
        }
        v
    }
}

/// Handle to the index. Readers call [`Index::snapshot`] and never block writers.
pub struct Index {
    root: PathBuf,
    fs: Arc<dyn Fs>,
    extractors: Arc<Extractors>,
    snap: ArcSwap<IndexSnap>,
    state: Mutex<State>,
}

/// Marks the start of a rescan; see [`Index::begin_rescan`].
pub struct RescanToken {
    start_gen: u64,
    base: Arc<IndexSnap>,
}

/// Entries found by a walk, not yet merged.
pub struct ScanResult {
    found: Vec<(VaultPath, Scanned)>,
}

enum Scanned {
    Same(Arc<NoteEntry>),
    New(Box<Loaded>),
}

impl Index {
    /// Walks `root` in parallel and builds the index with the built-in extractors.
    pub fn build(root: impl Into<PathBuf>, fs: Arc<dyn Fs>) -> Self {
        Self::with_extractors(root, fs, Extractors::default())
    }

    /// Like [`Index::build`] with a custom extractor set.
    pub fn with_extractors(root: impl Into<PathBuf>, fs: Arc<dyn Fs>, ex: Extractors) -> Self {
        let idx = Self {
            root: root.into(),
            fs,
            extractors: Arc::new(ex),
            snap: ArcSwap::from_pointee(IndexSnap::empty()),
            state: Mutex::new(State::default()),
        };
        idx.rescan();
        idx
    }

    /// Current immutable view.
    pub fn snapshot(&self) -> Arc<IndexSnap> {
        self.snap.load_full()
    }

    /// Current generation (grows with every applied batch and finished rescan).
    pub fn generation(&self) -> u64 {
        self.state.lock().unwrap().generation
    }

    /// Resolves the events against the disk, in one snapshot swap. Returns whether the
    /// index changed. `Rescan` walks everything (without holding the lock while
    /// walking, see [`Index::begin_rescan`]).
    pub fn apply(&self, events: Vec<IndexEvent>) -> bool {
        let mut rescan = false;
        let mut paths: Vec<VaultPath> = Vec::new();
        for e in events {
            match e {
                IndexEvent::Changed(p) | IndexEvent::Removed(p) => paths.push(p),
                IndexEvent::Renamed { from, to } | IndexEvent::DirRenamed { from, to } => {
                    paths.push(from);
                    paths.push(to);
                }
                IndexEvent::Rescan => rescan = true,
            }
        }
        paths.sort();
        paths.dedup();
        let mut changed = false;
        if !paths.is_empty() {
            let mut st = self.state.lock().unwrap();
            st.generation += 1;
            if st.scans_in_flight > 0 {
                // A running scan may have seen the state before this event, also for
                // paths the index does not hold (yet): the hint outranks it.
                let g = st.generation;
                for p in &paths {
                    st.tombstones.insert(p.clone(), g);
                }
            }
            changed = self.reconcile(&mut st, &paths);
            if changed {
                self.publish(&mut st);
            }
        }
        if rescan {
            changed |= self.rescan();
        }
        changed
    }

    fn reconcile(&self, st: &mut State, paths: &[VaultPath]) -> bool {
        // Expand each hint to the files it covers: the file itself, known entries
        // below it and, when it is a directory, everything on disk below it.
        let mut todo: Vec<VaultPath> = Vec::new();
        for p in paths {
            if indexable(p) {
                todo.push(p.clone());
            }
            todo.extend(st.under(p));
            if dir_indexable(p) {
                todo.extend(walk(&*self.fs, &self.root, p.as_str(), 0));
            }
        }
        todo.sort();
        todo.dedup();
        let loads: Vec<(VaultPath, Load)> = todo
            .into_par_iter()
            .map(|p| {
                let l = load(
                    &*self.fs,
                    &self.root,
                    &p,
                    st.entries.get(&p),
                    &self.extractors,
                );
                (p, l)
            })
            .collect();
        let mut changed = false;
        let mut fresh: Vec<(VaultPath, Loaded)> = Vec::new();
        for (p, l) in loads {
            match l {
                Load::Skip => {}
                Load::Gone => changed |= st.remove(&p),
                Load::Same(mtime) => {
                    if let Some(old) = st.entries.get(&p)
                        && old.mtime_ns != mtime
                    {
                        let e = Arc::new(clone_with(old, mtime, st.generation));
                        st.put(p, e);
                        changed = true;
                    }
                }
                Load::New(l) => fresh.push((p, *l)),
            }
        }
        for (p, e) in st.intern(fresh) {
            st.put(p, e);
            changed = true;
        }
        changed
    }

    /// Publishes the snapshot for the entries in `st` (call with the lock held).
    fn publish(&self, st: &mut State) {
        let prev = self.snap.load_full();
        let snap = st.snapshot(&prev);
        drop(self.snap.swap(Arc::new(snap)));
        // Freeing the old snapshot (tens of thousands of `Arc`s) is not the writer's job.
        if Arc::strong_count(&prev) == 1 {
            rayon::spawn(move || drop(prev));
        }
    }

    /// Starts a rescan: records the generation so that results of the walk never
    /// overwrite updates applied after this call. Pair with [`Index::scan`] and
    /// [`Index::finish_rescan`].
    pub fn begin_rescan(&self) -> RescanToken {
        let mut st = self.state.lock().unwrap();
        st.scans_in_flight += 1;
        RescanToken {
            start_gen: st.generation,
            base: self.snap.load_full(),
        }
    }

    /// Walks and reads the whole vault. Holds no lock.
    pub fn scan(&self, token: &RescanToken) -> ScanResult {
        let files = walk(&*self.fs, &self.root, "", 0);
        let found = files
            .into_par_iter()
            .filter_map(|p| {
                let existing = token.base.get(&p);
                match load(&*self.fs, &self.root, &p, existing, &self.extractors) {
                    Load::New(l) => Some((p, Scanned::New(l))),
                    Load::Same(_) => existing.map(|e| (p, Scanned::Same(e.clone()))),
                    Load::Gone | Load::Skip => None,
                }
            })
            .collect();
        ScanResult { found }
    }

    /// Merges a scan: paths changed or removed after [`Index::begin_rescan`] keep their
    /// newer state; everything else takes the scan's result, and entries the scan did
    /// not see (and nothing newer touched) are removed.
    pub fn finish_rescan(&self, token: RescanToken, res: ScanResult) -> bool {
        let mut st = self.state.lock().unwrap();
        st.generation += 1;
        let start = token.start_gen;
        let mut changed = false;
        let mut fresh: Vec<(VaultPath, Loaded)> = Vec::new();
        let mut seen: std::collections::HashSet<VaultPath> =
            std::collections::HashSet::with_capacity(res.found.len());
        for (p, s) in res.found {
            seen.insert(p.clone());
            let existing = st.entries.get(&p);
            if existing.is_some_and(|e| e.generation > start) || st.tombstoned(&p, start) {
                continue;
            }
            match s {
                Scanned::Same(e) => {
                    if existing.is_none_or(|x| x.hash != e.hash || x.mtime_ns != e.mtime_ns) {
                        st.put(p, e);
                        changed = true;
                    }
                }
                Scanned::New(l) => fresh.push((p, *l)),
            }
        }
        for (p, e) in st.intern(fresh) {
            st.put(p, e);
            changed = true;
        }
        let stale: Vec<VaultPath> = st
            .entries
            .iter()
            .filter(|(p, e)| e.generation <= start && !seen.contains(*p))
            .map(|(p, _)| p.clone())
            .collect();
        for p in stale {
            changed |= st.remove_entry(&p);
        }
        st.scans_in_flight -= 1;
        if st.scans_in_flight == 0 {
            st.tombstones.clear();
        }
        if changed || self.snap.load().notes.is_empty() {
            self.publish(&mut st);
        }
        changed
    }

    /// `begin_rescan`, `scan` and `finish_rescan` in one call.
    pub fn rescan(&self) -> bool {
        let t = self.begin_rescan();
        let r = self.scan(&t);
        self.finish_rescan(t, r)
    }

    /// Root folder of the index.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Id of a path in the current snapshot.
    pub fn id_of(&self, p: &VaultPath) -> Option<NoteId> {
        self.snap.load().by_path.get(p).copied()
    }
}

/// Copy of `e` with a new modification time (the content is unchanged).
fn clone_with(e: &NoteEntry, mtime_ns: i128, generation: u64) -> NoteEntry {
    NoteEntry {
        path: e.path.clone(),
        hash: e.hash,
        mtime_ns,
        size: e.size,
        generation,
        meta: e.meta.clone(),
        meta_error: e.meta_error.clone(),
        title: e.title.clone(),
        headings: e.headings.clone(),
        links: e.links.clone(),
        wikilinks: e.wikilinks.clone(),
        tasks: e.tasks.clone(),
        cites: e.cites.clone(),
        text: e.text.clone(),
        text_lc: e.text_lc.clone(),
        title_lc: e.title_lc.clone(),
        headings_lc: e.headings_lc.clone(),
        body_line_offset: e.body_line_offset,
        terms: e.terms.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yantt_vault::fs::MemFs;

    fn vp(s: &str) -> VaultPath {
        VaultPath::from_rel(s).unwrap()
    }

    fn setup(files: &[(&str, &str)]) -> (Arc<MemFs>, Index) {
        let fs = Arc::new(MemFs::new());
        fs.create_dir_all(Path::new("/v")).unwrap();
        for (p, t) in files {
            put(&fs, p, t);
        }
        let idx = Index::build("/v", fs.clone());
        (fs, idx)
    }

    fn put(fs: &MemFs, p: &str, t: &str) {
        let abs = Path::new("/v").join(p);
        fs.create_dir_all(abs.parent().unwrap()).unwrap();
        fs.write(&abs, t.as_bytes());
    }

    fn paths(i: &Index) -> Vec<String> {
        i.snapshot()
            .notes
            .iter()
            .map(|n| n.path.as_str().to_owned())
            .collect()
    }

    #[test]
    fn walk_filters() {
        let (_fs, i) = setup(&[
            ("a.md", "x"),
            ("d/b.MD", "x"),
            ("c.txt", "x"),
            (".hidden/h.md", "x"),
            (".dot.md", "x"),
            ("node_modules/n.md", "x"),
            ("d/node_modules/n.md", "x"),
            (".git/g.md", "x"),
            (".yantt-tmp-1", "x"),
            (".yantt-displaced-2.md", "x"),
            ("d/.yantt-tmp-3.md", "x"),
        ]);
        assert_eq!(paths(&i), ["a.md", "d/b.MD"]);
        assert!(indexable(&vp("a/b.md")));
        assert!(!indexable(&vp("a/.b.md")));
        assert!(!indexable(&vp("node_modules/b.md")));
    }

    #[test]
    fn changed_removed_renamed_and_hash_skip() {
        let (fs, i) = setup(&[("a.md", "# A\n"), ("d/b.md", "b")]);
        let g0 = i.snapshot().notes[0].clone();
        assert!(
            !i.apply(vec![IndexEvent::Changed(vp("a.md"))]),
            "unchanged: no swap"
        );
        assert!(Arc::ptr_eq(&g0, &i.snapshot().notes[0]));

        put(&fs, "a.md", "# A2\n");
        assert!(i.apply(vec![IndexEvent::Changed(vp("a.md"))]));
        assert_eq!(i.snapshot().notes[0].title, "A2");

        // Same content, new mtime: entry replaced, content-derived data equal.
        put(&fs, "a.md", "# A2\n");
        assert!(i.apply(vec![IndexEvent::Changed(vp("a.md"))]));
        assert_eq!(i.snapshot().notes[0].title, "A2");

        fs.rename(Path::new("/v/a.md"), Path::new("/v/z.md"), false)
            .unwrap();
        i.apply(vec![IndexEvent::Renamed {
            from: vp("a.md"),
            to: vp("z.md"),
        }]);
        assert_eq!(paths(&i), ["d/b.md", "z.md"]);

        let abs = Path::new("/v/d/b.md");
        fs.remove(abs).unwrap();
        i.apply(vec![IndexEvent::Removed(vp("d/b.md"))]);
        assert_eq!(paths(&i), ["z.md"]);
    }

    #[test]
    fn removed_event_for_existing_file_keeps_it_and_changed_for_missing_removes_it() {
        let (fs, i) = setup(&[("a.md", "x")]);
        i.apply(vec![IndexEvent::Removed(vp("a.md"))]);
        assert_eq!(paths(&i), ["a.md"]);
        fs.remove(Path::new("/v/a.md")).unwrap();
        i.apply(vec![IndexEvent::Changed(vp("a.md"))]);
        assert!(paths(&i).is_empty());
    }

    #[test]
    fn dir_events_cover_trees() {
        let (fs, i) = setup(&[
            ("old/a.md", "x"),
            ("old/sub/b.md", "y"),
            ("a-b.md", "z"),
            ("old0.md", "w"),
        ]);
        // Directory renamed on disk (MemFs renames nodes one by one).
        for (f, t) in [("old/a.md", "new/a.md"), ("old/sub/b.md", "new/sub/b.md")] {
            put(&fs, t, "");
            let data = fs.read(&Path::new("/v").join(f)).unwrap();
            fs.write(&Path::new("/v").join(t), &data);
            fs.remove(&Path::new("/v").join(f)).unwrap();
        }
        i.apply(vec![IndexEvent::DirRenamed {
            from: vp("old"),
            to: vp("new"),
        }]);
        assert_eq!(paths(&i), ["a-b.md", "new/a.md", "new/sub/b.md", "old0.md"]);
        // Removing a directory by a single event drops the whole tree.
        fs.remove(Path::new("/v/new/a.md")).unwrap();
        fs.remove(Path::new("/v/new/sub/b.md")).unwrap();
        i.apply(vec![IndexEvent::Removed(vp("new"))]);
        assert_eq!(paths(&i), ["a-b.md", "old0.md"]);
    }

    #[test]
    fn rescan_never_overwrites_newer_updates() {
        let (fs, i) = setup(&[("a.md", "one"), ("gone.md", "g"), ("keep.md", "k")]);
        put(&fs, "a.md", "two");
        let tok = i.begin_rescan();
        let res = i.scan(&tok); // sees "two"
        // After the scan started: a.md changes again, gone.md is deleted, new.md appears.
        put(&fs, "a.md", "three");
        fs.remove(Path::new("/v/gone.md")).unwrap();
        put(&fs, "new.md", "n");
        i.apply(vec![
            IndexEvent::Changed(vp("a.md")),
            IndexEvent::Removed(vp("gone.md")),
            IndexEvent::Changed(vp("new.md")),
        ]);
        i.finish_rescan(tok, res);
        let s = i.snapshot();
        assert_eq!(&*s.get(&vp("a.md")).unwrap().text, "three");
        assert!(
            s.get(&vp("gone.md")).is_none(),
            "tombstone beats the stale scan"
        );
        assert!(s.get(&vp("new.md")).is_some());
        assert!(s.get(&vp("keep.md")).is_some());
    }

    #[test]
    fn rescan_removes_what_the_scan_did_not_see_and_clears_tombstones() {
        let (fs, i) = setup(&[("a.md", "x"), ("b.md", "y")]);
        fs.remove(Path::new("/v/b.md")).unwrap();
        assert!(i.apply(vec![IndexEvent::Rescan]));
        assert_eq!(paths(&i), ["a.md"]);
        assert!(i.state.lock().unwrap().tombstones.is_empty());
        assert_eq!(i.state.lock().unwrap().scans_in_flight, 0);
    }

    #[test]
    fn generation_grows() {
        let (fs, i) = setup(&[("a.md", "x")]);
        let g = i.generation();
        put(&fs, "a.md", "y");
        i.apply(vec![IndexEvent::Changed(vp("a.md"))]);
        assert!(i.generation() > g);
        assert!(i.snapshot().notes[0].generation > g);
    }

    #[test]
    fn terms_follow_updates() {
        let (fs, i) = setup(&[("a.md", "alpha beta")]);
        assert_eq!(i.snapshot().term("alpha"), [0]);
        put(&fs, "a.md", "gamma");
        i.apply(vec![IndexEvent::Changed(vp("a.md"))]);
        let s = i.snapshot();
        assert!(s.term("alpha").is_empty());
        assert_eq!(s.term("gamma"), [0]);
    }

    fn fresh_dump(fs: &Arc<MemFs>) -> String {
        Index::build("/v", fs.clone()).snapshot().dump()
    }

    #[test]
    fn content_updates_patch_the_snapshot_like_a_rebuild() {
        let (fs, i) = setup(&[
            ("a.md", "[[b]] [[Fancy]] alpha"),
            ("b.md", "---\ntitle: Fancy\ntype: t\n---\n[[a]] beta"),
            ("d/c.md", "[[fancy]] [[d/c]] gamma [x](../a.md)"),
        ]);
        assert_eq!(i.snapshot().dump(), fresh_dump(&fs));
        let steps = [
            // Title vanishes: links to it re-resolve in notes that did not change.
            ("b.md", "[[a]] beta"),
            // Title appears elsewhere.
            (
                "d/c.md",
                "---\ntitle: Fancy\ntopics: [x]\ncreated: 2026-02-03\n---\n[[b]]",
            ),
            ("a.md", "[[b]] [[Fancy]] [[nothing]] delta"),
            ("d/c.md", "---\ntitle: Other\n---\n"),
            ("b.md", "---\ntitle: Fancy\n---\n- [ ] t"),
            ("a.md", ""),
        ];
        for (p, t) in steps {
            let before = i.snapshot();
            put(&fs, p, t);
            assert!(i.apply(vec![IndexEvent::Changed(vp(p))]));
            let after = i.snapshot();
            assert_eq!(after.dump(), fresh_dump(&fs), "after {p}");
            // Untouched notes stay shared.
            let shared = after
                .notes
                .iter()
                .zip(&before.notes)
                .filter(|(a, b)| Arc::ptr_eq(a, b))
                .count();
            assert_eq!(shared, after.notes.len() - 1);
        }
    }

    #[test]
    fn mtime_only_change_and_batches_patch_too() {
        let (fs, i) = setup(&[("a.md", "x [[b]]"), ("b.md", "y"), ("c.md", "z")]);
        put(&fs, "a.md", "x [[b]]"); // same bytes, new mtime
        i.apply(vec![IndexEvent::Changed(vp("a.md"))]);
        assert_eq!(i.snapshot().dump(), fresh_dump(&fs));
        put(&fs, "a.md", "new [[c]]");
        put(&fs, "b.md", "[[a]] [[c]]");
        put(&fs, "c.md", "---\ntitle: A\n---\n[[a]]");
        i.apply(vec![
            IndexEvent::Changed(vp("a.md")),
            IndexEvent::Changed(vp("b.md")),
            IndexEvent::Changed(vp("c.md")),
        ]);
        let s = i.snapshot();
        assert_eq!(s.dump(), fresh_dump(&fs));
        assert_eq!(s.term("new"), [0]);
    }
}
