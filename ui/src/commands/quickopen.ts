import type { HeadingItem, NoteSummary, SearchHit } from "../gen";
import { dispatch } from "../ipc";
import { listFacets, listNotes, type FacetList, type NoteList } from "../notes/cache";
import { isTight, rank } from "../shell/fuzzy";
import { isInfraPath } from "../views/lenses";
import { openNoteAt, type At } from "../editor/navigate";
import { commands, runCommand, type Command } from "../registry";
import { bindingFor } from "../shell/keys";
import { recentPaths } from "../notes/recent";
import { toastError } from "../shell/toast";
import { openQuickInput, type Item, type QuickInputMode, type QuickInputOptions } from "../shell/quickinput";
import { errorText } from "../util/error";

const RECENT_MAX = 5;
const recent: string[] = [];

export function resetRecentCommands(): void {
  recent.length = 0;
}

const RECENT = "Recent";
const GENERAL = "General";

/** The category of a command title: the text before the first `:` ("Layout: Write" -> "Layout"). */
export function categoryOf(title: string): string {
  const i = title.indexOf(":");
  return i > 0 ? title.slice(0, i).trim() : GENERAL;
}

/** Every available command: recent ones first (header "Recent"), then by category, then by title. */
export function commandItems(): Item[] {
  const avail = commands.all().filter((c: Command) => !c.when || c.when());
  const mk = (c: Command, group: string): Item => {
    const key = bindingFor(c.id);
    return { id: c.id, label: c.title, group, hint: c.id, ...(key ? { shortcut: key } : {}) };
  };
  const first = recent.map((id) => avail.find((c) => c.id === id)).filter((c): c is Command => !!c);
  const rest = avail
    .filter((c) => !first.includes(c))
    .sort((a, b) => {
      const ca = categoryOf(a.title);
      const cb = categoryOf(b.title);
      if (ca !== cb) return ca === GENERAL ? 1 : cb === GENERAL ? -1 : ca.localeCompare(cb);
      return a.title.localeCompare(b.title);
    });
  return [...first.map((c) => mk(c, RECENT)), ...rest.map((c) => mk(c, categoryOf(c.title)))];
}

function runPicked(item: Item): void {
  recent.unshift(item.id);
  const seen = new Set<string>();
  const dedup = recent.filter((id) => !seen.has(id) && seen.add(id));
  recent.length = 0;
  recent.push(...dedup.slice(0, RECENT_MAX));
  runCommand(item.id).catch((e) => toastError(`${item.label} failed: ${errorText(e)}`));
}

export const commandMode: QuickInputMode = {
  placeholder: "Type a command",
  items: commandItems,
  onPick: runPicked,
  limit: Infinity,
};

export interface SearchReply {
  hits: SearchHit[];
  total: number;
  partial: boolean;
  indexing: boolean;
}

export interface QuickOpenDeps {
  notes(): Promise<NoteList>;
  search(query: string, limit: number): Promise<SearchReply>;
  open(path: string, at?: At): void;
  /** Facet values with counts (`topic:` and `type:` suggestions). */
  facets?(): Promise<FacetList>;
  /** Headings of a note on disk (`note#heading` rows). */
  headings?(path: string): Promise<HeadingItem[]>;
}

const defaultListDeps: QuickOpenDeps = {
  notes: listNotes,
  facets: listFacets,
  async headings(path) {
    const r = await dispatch({ type: "headings", data: { path } });
    if (r.type !== "headings") throw new Error(`unexpected reply: ${r.type}`);
    return r.data.headings;
  },
  async search(query, limit) {
    const r = await dispatch({ type: "search", data: { query, limit } });
    if (r.type !== "searchResults") throw new Error(`unexpected reply: ${r.type}`);
    return r.data;
  },
  open: openNoteAt,
};

/** A query with a facet or date token (`type:meeting topic:tsn foo`) goes to the core search. */
const FACET_TOKEN = /(^|\s)(type|topic|folder|created|before|after|re):/i;

export function isFacetQuery(q: string): boolean {
  return FACET_TOKEN.test(q);
}

/** Splits `foo#intro` into the note part and the heading (null without `#`). */
export function splitHeading(q: string): { note: string; heading: string | null } {
  const i = q.indexOf("#");
  if (i < 0) return { note: q, heading: null };
  return { note: q.slice(0, i).trim(), heading: q.slice(i + 1).trim() };
}

const INDEXING: Item = { id: "", label: "indexing…", disabled: true };

/** Quick-open order (D108): notes opened in this session first (latest first), then by title. */
export function noteItems(notes: NoteSummary[], recent: readonly string[] = recentPaths()): Item[] {
  const rank = new Map(recent.map((p, i) => [p, i]));
  return [...notes]
    .sort((a, b) => {
      const ra = rank.get(a.path) ?? Infinity;
      const rb = rank.get(b.path) ?? Infinity;
      if (ra !== rb) return ra < rb ? -1 : 1;
      return a.title.localeCompare(b.title, undefined, { sensitivity: "base" }) || (a.path < b.path ? -1 : 1);
    })
    .map((n) => ({
      id: n.path,
      label: n.title,
      detail: n.type ? `${n.path} · ${n.type}` : n.path,
      key: `${n.title} ${n.path}`,
    }));
}

function hitItems(r: SearchReply, facetQuery = false): Item[] {
  if (r.indexing) return [INDEXING];
  return r.hits.map((h) => {
    const snippet = h.snippet.trim();
    const where = h.type ? `${h.path} · ${h.type}` : h.path;
    return {
      id: h.path + ":" + h.line,
      label: h.title,
      // Facet rows keep path and type next to the matching line (ux3#7).
      detail: facetQuery ? (snippet ? `${where} · ${snippet}` : where) : snippet || h.path,
      data: { path: h.path, line: h.line },
    };
  });
}

interface Completion {
  complete: string;
}

const FACET_TAIL = /(^|\s)(type|topic|folder):([^\s]*)$/i;

/**
 * Rows that complete the facet value being typed (`topic:ts` -> `topic:tsn`), or null when the
 * query does not end in a facet token or its value is already complete.
 */
export function facetSuggestions(q: string, facets: FacetList, notes: readonly NoteSummary[]): Item[] | null {
  const m = FACET_TAIL.exec(q);
  if (!m) return null;
  const key = m[2]!.toLowerCase();
  const partial = m[3]!.replace(/^"|"$/g, "").toLowerCase();
  const head = q.slice(0, q.length - m[0].length + m[1]!.length);
  let values: { name: string; count: number }[];
  if (key === "folder") {
    const counts = new Map<string, number>();
    for (const n of notes) {
      const parts = n.path.split("/").slice(0, -1);
      for (let i = 1; i <= parts.length; i++) {
        const d = parts.slice(0, i).join("/");
        counts.set(d, (counts.get(d) ?? 0) + 1);
      }
    }
    values = [...counts].map(([name, count]) => ({ name, count })).sort((a, b) => a.name.localeCompare(b.name));
  } else values = key === "type" ? facets.types : facets.topics;
  if (partial && values.some((v) => v.name.toLowerCase() === partial)) return null;
  const starts = values.filter((v) => v.name.toLowerCase().startsWith(partial));
  const has = values.filter((v) => !v.name.toLowerCase().startsWith(partial) && v.name.toLowerCase().includes(partial));
  const rows = [...starts, ...has].slice(0, 50).map(
    (v): Item => ({
      id: `${key}:${v.name}`,
      label: `${key}:${/\s/.test(v.name) ? `"${v.name}"` : v.name}`,
      detail: `${v.count} note${v.count === 1 ? "" : "s"}`,
      data: { complete: `${head}${key}:${/\s/.test(v.name) ? `"${v.name}"` : v.name} ` } satisfies Completion,
    }),
  );
  return rows.length ? rows : [{ id: "", label: `No ${key} starting with "${partial}"`, disabled: true }];
}

export function openPalette(): () => void {
  return openQuickInput(commandMode);
}

const MIN_TEXT_QUERY = 2;

export function openQuickOpen(deps: QuickOpenDeps = defaultListDeps, initial = ""): () => void {
  return openQuickInput({
    placeholder: "Go to file: title, text, type:x topic:y, name#heading (> for commands)",
    initial,
    async items() {
      const r = await deps.notes();
      return r.indexing ? [INDEXING] : noteItems(r.notes);
    },
    matchQuery: (q) => splitHeading(q).note,
    // Scattered-letter matches ("sched" in "Thesis outline") are noise; body text finds the rest.
    accept: (r) => isTight(r.matches, r.item.key ?? r.item.label),
    append: async (q, shown) => {
      const { note, heading } = splitHeading(q);
      if (heading !== null) {
        // `note#head`: list the best note's headings that fit.
        const first = shown.find((i) => !i.disabled && i.id);
        if (!first || !deps.headings) return [];
        const title = first.label;
        const hs = await deps.headings(first.id);
        const rows = heading === "" ? hs : rank(heading, hs, (h) => h.text, 20).map((r) => r.item);
        return rows.slice(0, 20).map((h): Item => ({ id: `${first.id}#${h.line}`, label: `${title} › ${h.text}`, detail: `${first.id} · line ${h.line}`, data: { path: first.id, line: h.line } }));
      }
      const t = note.trim();
      if (t.length < MIN_TEXT_QUERY) return [];
      const r = await deps.search(t, 20);
      if (r.indexing) return [];
      const have = new Set(shown.map((i) => i.id));
      return hitItems({ ...r, hits: r.hits.filter((h) => !have.has(h.path) && !isInfraPath(h.path, h.type)) }).map((i) => ({ ...i, detail: `in text · ${(i.detail ?? "").trim()}`.replace(/ · $/, "") }));
    },
    empty: (q) =>
      isFacetQuery(q)
        ? `No matches — try fewer filters, a shorter value, or check the spelling of type: / topic:`
        : `No matches for "${q.trim()}" — try fewer letters, a word from the text, type:meeting, topic:name or note#heading`,
    isSearch: isFacetQuery,
    async search(q) {
      if (deps.facets) {
        const [f, n] = await Promise.all([deps.facets(), deps.notes()]);
        const s = facetSuggestions(q, f, n.notes);
        if (s) return s;
      }
      return hitItems(await deps.search(q, 50), true);
    },
    onPick(item, q) {
      const data = item.data as ({ path: string; line: number } & Partial<Completion>) | Completion | undefined;
      if (data && "complete" in data && data.complete) {
        openQuickOpen(deps, data.complete);
        return;
      }
      const hit = data as { path: string; line: number } | undefined;
      if (hit) {
        deps.open(hit.path, hit.line > 0 ? { line: hit.line } : undefined);
        return;
      }
      const { heading } = splitHeading(q);
      deps.open(item.id, heading ? { heading } : undefined);
    },
    prefixModes: { ">": commandMode },
  });
}

/** Idle time after the last keystroke before the vault search asks the core. */
export const VAULT_SEARCH_DEBOUNCE_MS = 150;

/** Full-text search over note contents: every query of 2+ characters goes to the core search. */
export function vaultSearchMode(deps: QuickOpenDeps = defaultListDeps): QuickInputOptions {
  let seq = 0;
  return {
    placeholder: "Search in vault: words from the text (type:x topic:y filters work too)",
    items: () => [],
    isSearch: (q) => q.trim().length >= MIN_TEXT_QUERY,
    // Debounced; a query superseded while waiting never reaches the core (the box drops its result).
    search: async (q) => {
      const mine = ++seq;
      await new Promise((r) => setTimeout(r, VAULT_SEARCH_DEBOUNCE_MS));
      if (mine !== seq) return [];
      return hitItems(await deps.search(q.trim(), 50), true);
    },
    empty: (q) => (q.trim().length < MIN_TEXT_QUERY ? "Type at least 2 characters" : `No notes contain "${q.trim()}"`),
    onPick(item) {
      const hit = item.data as { path: string; line: number } | undefined;
      if (hit) deps.open(hit.path, hit.line > 0 ? { line: hit.line } : undefined);
    },
  };
}

export function openVaultSearch(deps: QuickOpenDeps = defaultListDeps, initial = ""): () => void {
  return openQuickInput({ ...vaultSearchMode(deps), initial });
}

export function registerQuickInputCommands(deps: QuickOpenDeps = defaultListDeps): void {
  if (!commands.has("workbench.palette"))
    commands.register("workbench.palette", {
      id: "workbench.palette",
      title: "Show All Commands",
      keybinding: "Ctrl+Shift+P",
      global: true,
      run: () => void openPalette(),
    });
  if (!commands.has("workbench.quickOpen"))
    commands.register("workbench.quickOpen", {
      id: "workbench.quickOpen",
      title: "Go to File…",
      keybinding: "Ctrl+P",
      global: true,
      run: () => void openQuickOpen(deps),
    });
}
