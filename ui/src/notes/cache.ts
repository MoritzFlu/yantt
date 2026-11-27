import type { FacetCount, NoteSummary, Reply } from "../gen";
import { dispatch, onCoreEvent } from "../ipc";

export interface NoteList {
  notes: NoteSummary[];
  /** The core is still building the index; `notes` is empty. */
  indexing: boolean;
}

export interface FacetList {
  types: FacetCount[];
  topics: FacetCount[];
  inbox: number;
  indexing: boolean;
}

let notes: Promise<NoteList> | null = null;
let facets: Promise<FacetList> | null = null;
let last: NoteSummary[] | null = null;
let generation = 0;
let subscribed = false;
const listeners = new Set<() => void>();

function ensureSubscribed(): void {
  if (subscribed) return;
  subscribed = true;
  onCoreEvent((e) => {
    if (e.type === "indexChanged") invalidateNotes();
  });
}

/** Forgets the cached lists and tells subscribers (also called on every `indexChanged`). */
export function invalidateNotes(): void {
  notes = null;
  facets = null;
  generation++;
  for (const f of [...listeners]) f();
}

/** Calls `f` after the cache was invalidated; returns an unsubscribe. */
export function onNotesChange(f: () => void): () => void {
  ensureSubscribed();
  listeners.add(f);
  return () => void listeners.delete(f);
}

/** Test hook: drops the cache without notifying. */
export function resetNotesCache(): void {
  notes = null;
  facets = null;
  last = null;
  generation = 0;
  listeners.clear();
}

function unexpected(r: Reply): Error {
  return new Error(`unexpected reply: ${r.type}`);
}

/** The notes of the vault (one ListNotes per index generation; an "indexing" reply is not cached). */
export function listNotes(): Promise<NoteList> {
  ensureSubscribed();
  if (notes) return notes;
  const gen = generation;
  const p = (async (): Promise<NoteList> => {
    const r = await dispatch({ type: "listNotes" });
    if (r.type !== "notes") throw unexpected(r);
    if (!r.data.indexing && gen === generation) last = r.data.notes;
    return r.data;
  })();
  notes = p;
  p.then(
    (v) => {
      if (v.indexing && notes === p) notes = null;
    },
    () => {
      if (notes === p) notes = null;
    },
  );
  return p;
}

/** The last complete note list, without a round trip (null before the first one arrived). */
export function cachedNotes(): NoteSummary[] | null {
  return last;
}

/** Facet counts (cached like the notes). */
export function listFacets(): Promise<FacetList> {
  ensureSubscribed();
  if (facets) return facets;
  const p = (async (): Promise<FacetList> => {
    const r = await dispatch({ type: "facets" });
    if (r.type !== "facets") throw unexpected(r);
    return r.data;
  })();
  facets = p;
  p.then(
    (v) => {
      if (v.indexing && facets === p) facets = null;
    },
    () => {
      if (facets === p) facets = null;
    },
  );
  return p;
}

const norm = (s: string): string => s.normalize("NFC").toLowerCase();

/** D27: like `norm`, with space, `-` and `_` treated as the same character. */
export const linkNorm = (s: string): string => norm(s).replace(/[ _]/g, "-");

/** Same key as the index: trimmed, NFC, lowercase, without a trailing `.md`. */
export function linkKey(target: string): string {
  const t = linkNorm(target.trim());
  return t.endsWith(".md") ? t.slice(0, -3) : t;
}

const stemOf = (path: string): string => {
  const f = path.slice(path.lastIndexOf("/") + 1);
  const i = f.lastIndexOf(".");
  return i < 0 ? f : f.slice(0, i);
};

interface Maps {
  byStem: Map<string, NoteSummary[]>;
  byTitle: Map<string, NoteSummary[]>;
}
const mapsFor = new WeakMap<NoteSummary[], Maps>();

function maps(list: NoteSummary[]): Maps {
  let m = mapsFor.get(list);
  if (!m) {
    m = { byStem: new Map(), byTitle: new Map() };
    const add = (map: Map<string, NoteSummary[]>, k: string, n: NoteSummary): void => {
      const l = map.get(k);
      if (l) l.push(n);
      else map.set(k, [n]);
    };
    for (const n of list) {
      add(m.byStem, linkNorm(stemOf(n.path)), n);
      add(m.byTitle, linkNorm(n.title), n);
    }
    mapsFor.set(list, m);
  }
  return m;
}

export interface Resolved {
  note: NoteSummary;
  ambiguous: boolean;
}

/**
 * The text to put into `[[...]]` for the note at `path`: its stem, or when that
 * stem is shared by several notes (D27 normalisation) the shortest path suffix
 * without `.md` that resolves to this note alone (`projects/todo`).
 */
export function linkTargetFor(list: NoteSummary[], path: string): string {
  const stem = stemOf(path);
  const shared = (maps(list).byStem.get(linkNorm(stem)) ?? []).length > 1;
  if (!shared) return stem;
  const segs = (path.endsWith(".md") ? path.slice(0, -3) : path).split("/");
  for (let k = 2; k <= segs.length; k++) {
    const cand = segs.slice(-k).join("/");
    const r = resolveWikiTarget(list, cand);
    if (r && !r.ambiguous && r.note.path === path) return cand;
  }
  return segs.join("/");
}

/**
 * Resolves a wiki-link target like the index does (D19): file stem or `title:`,
 * case-insensitive; with a `/` the path suffix must match; ambiguity picks the
 * shortest path.
 */
export function resolveWikiTarget(list: NoteSummary[], target: string): Resolved | null {
  const t = linkKey(target);
  if (t === "") return null;
  const cands: NoteSummary[] = [];
  if (t.includes("/")) {
    const last = t.slice(t.lastIndexOf("/") + 1);
    const suffix = `/${t}`;
    for (const n of maps(list).byStem.get(last) ?? []) {
      let p = linkNorm(n.path);
      if (p.endsWith(".md")) p = p.slice(0, -3);
      if (p === t || p.endsWith(suffix)) cands.push(n);
    }
  } else {
    const m = maps(list);
    cands.push(...(m.byStem.get(t) ?? []));
    for (const n of m.byTitle.get(t) ?? []) if (!cands.includes(n)) cands.push(n);
  }
  if (cands.length === 0) return null;
  let best = cands[0]!;
  for (const c of cands) if (c.path.length < best.path.length) best = c;
  return { note: best, ambiguous: cands.length > 1 };
}
