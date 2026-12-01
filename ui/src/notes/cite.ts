import type { CiteItem, CiteSource } from "../gen";
import { dispatch } from "../ipc";

/** What the card and the pills know about one citation key. */
export interface CiteState {
  /** `null`: the key is not in the bibliography. */
  item: CiteItem | null;
  /** Zotero could not be reached: a missing item may just not be known. */
  offline: boolean;
  /** Zotero runs, but Better BibTeX is not installed or enabled. */
  bbtMissing?: boolean;
}

export interface CiteResults {
  items: CiteItem[];
  source: CiteSource;
  offline: boolean;
  bbtMissing?: boolean;
}

/** The reason shown when Zotero runs but Better BibTeX does not answer. */
export const BBT_MISSING = "Zotero is running, but Better BibTeX is not installed or enabled (Zotero → Tools → Plugins).";

const TTL_MS = 60_000;
const known = new Map<string, { state: CiteState; at: number }>();
const pending = new Map<string, Promise<CiteState>>();
const listeners = new Set<() => void>();

/** Calls `f` whenever a key got resolved; returns an unsubscribe. */
export function onCiteChange(f: () => void): () => void {
  listeners.add(f);
  return () => void listeners.delete(f);
}

/** The known state of `key`, or `undefined` while it was never asked for (or the answer expired). */
export function cachedCite(key: string): CiteState | undefined {
  const e = known.get(key);
  return e && Date.now() - e.at < TTL_MS ? e.state : undefined;
}

/** Resolves `key` through the core (one request per key and minute). */
export function citeInfo(key: string): Promise<CiteState> {
  const hit = cachedCite(key);
  if (hit) return Promise.resolve(hit);
  const inflight = pending.get(key);
  if (inflight) return inflight;
  const p = dispatch({ type: "citeInfo", data: { citekey: key } })
    .then((r): CiteState => {
      if (r.type !== "citeInfo") throw new Error(`unexpected reply: ${r.type}`);
      return { item: r.data.item, offline: r.data.offline, bbtMissing: r.data.bbtMissing };
    })
    .catch((): CiteState => ({ item: null, offline: true }))
    .then((state) => {
      known.set(key, { state, at: Date.now() });
      pending.delete(key);
      for (const f of [...listeners]) f();
      return state;
    });
  pending.set(key, p);
  return p;
}

/** Fuzzy search of the bibliography; also fills the key cache. */
export async function citeSearch(query: string, limit = 30): Promise<CiteResults> {
  const r = await dispatch({ type: "citeSearch", data: { query, limit } });
  if (r.type !== "citeResults") throw new Error(`unexpected reply: ${r.type}`);
  const now = Date.now();
  for (const item of r.data.items) known.set(item.citekey, { state: { item, offline: r.data.offline, bbtMissing: r.data.bbtMissing }, at: now });
  return r.data;
}

/** "Smith 2020" (or just the author / year / key that is known). */
export function shortLabel(i: CiteItem): string {
  return [i.shortAuthors, i.year].filter((x): x is string => !!x).join(" ") || i.citekey;
}

/** The completion label: "Author Year — Title". */
export function optionLabel(i: CiteItem): string {
  const head = shortLabel(i);
  return i.title ? `${head} — ${i.title}` : head;
}

/** Test hook. */
export function resetCiteCache(): void {
  known.clear();
  pending.clear();
  listeners.clear();
}
