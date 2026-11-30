import type { NoteSummary, SearchHit } from "../gen";
import { dispatch } from "../ipc";
import { listNotes, type NoteList } from "../notes/cache";
import { openNoteAt, type At } from "../editor/navigate";
import { commands, runCommand, type Command } from "../registry";
import { bindingFor } from "../shell/keys";
import { toastError } from "../shell/toast";
import { openQuickInput, type Item, type QuickInputMode } from "../shell/quickinput";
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
}

const defaultListDeps: QuickOpenDeps = {
  notes: listNotes,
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

export function noteItems(notes: NoteSummary[]): Item[] {
  return [...notes]
    .sort((a, b) => b.mtime - a.mtime || (a.path < b.path ? -1 : 1))
    .map((n) => ({
      id: n.path,
      label: n.title,
      detail: n.type ? `${n.path} · ${n.type}` : n.path,
      key: `${n.title} ${n.path}`,
    }));
}

function hitItems(r: SearchReply): Item[] {
  if (r.indexing) return [INDEXING];
  return r.hits.map((h) => ({
    id: h.path + ":" + h.line,
    label: h.title,
    detail: h.snippet.trim() || h.path,
    data: { path: h.path, line: h.line },
  }));
}

export function openPalette(): () => void {
  return openQuickInput(commandMode);
}

export function openQuickOpen(deps: QuickOpenDeps = defaultListDeps): () => void {
  return openQuickInput({
    placeholder: "Go to file: title, path, type:x topic:y text, name#heading (type > for commands)",
    async items() {
      const r = await deps.notes();
      return r.indexing ? [INDEXING] : noteItems(r.notes);
    },
    matchQuery: (q) => splitHeading(q).note,
    isSearch: isFacetQuery,
    async search(q) {
      return hitItems(await deps.search(q, 50));
    },
    onPick(item, q) {
      const hit = item.data as { path: string; line: number } | undefined;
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
