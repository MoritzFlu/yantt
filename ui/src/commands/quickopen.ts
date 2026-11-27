import type { DirEntry } from "../gen";
import { dispatch } from "../ipc";
import { commands, runCommand, type Command } from "../registry";
import { defaultDeps } from "../views/explorer";
import { bindingFor } from "../shell/keys";
import { toast } from "../shell/toast";
import { openQuickInput, type Item, type QuickInputMode } from "../shell/quickinput";

const RECENT_MAX = 5;
const recent: string[] = [];

export function resetRecentCommands(): void {
  recent.length = 0;
}

function commandItems(): Item[] {
  const avail = commands.all().filter((c: Command) => !c.when || c.when());
  const mk = (c: Command): Item => {
    const key = bindingFor(c.id);
    return { id: c.id, label: c.title, ...(key ? { detail: key } : {}) };
  };
  const first = recent.map((id) => avail.find((c) => c.id === id)).filter((c): c is Command => !!c);
  const rest = avail.filter((c) => !first.includes(c));
  return [...first, ...rest].map(mk);
}

function runPicked(item: Item): void {
  recent.unshift(item.id);
  const seen = new Set<string>();
  const dedup = recent.filter((id) => !seen.has(id) && seen.add(id));
  recent.length = 0;
  recent.push(...dedup.slice(0, RECENT_MAX));
  runCommand(item.id).catch((e) => toast(e instanceof Error ? e.message : String(e)));
}

export const commandMode: QuickInputMode = {
  placeholder: "Type a command",
  items: commandItems,
  onPick: runPicked,
};

export interface QuickOpenDeps {
  list(dir: string | null): Promise<DirEntry[]>;
  open(path: string): void;
}

const defaultListDeps: QuickOpenDeps = {
  async list(dir) {
    const r = await dispatch({ type: "listDir", data: { dir } });
    if (r.type !== "dir") throw new Error(`unexpected reply: ${r.type}`);
    return r.data.entries;
  },
  open: defaultDeps.open,
};

/**
 * STUB: walks ListDir recursively on every open (no cache, there is no
 * explorer-refresh hook). M3 replaces this with the core index
 * (titles, facets, headings).
 */
export async function collectNotes(deps: Pick<QuickOpenDeps, "list">): Promise<Item[]> {
  const out: Item[] = [];
  const walk = async (dir: string | null): Promise<void> => {
    const entries = await deps.list(dir);
    const subdirs: string[] = [];
    for (const en of entries) {
      if (en.isDir) subdirs.push(en.path);
      else if (en.name.endsWith(".md")) out.push({ id: en.path, label: en.path.slice(0, -3) });
    }
    for (const d of subdirs) await walk(d);
  };
  await walk(null);
  return out;
}

export function openPalette(): () => void {
  return openQuickInput(commandMode);
}

export function openQuickOpen(deps: QuickOpenDeps = defaultListDeps): () => void {
  return openQuickInput({
    placeholder: "Go to file (type > for commands)",
    items: () => collectNotes(deps),
    onPick: (item) => deps.open(item.id),
    prefixModes: { ">": commandMode },
  });
}

export function registerQuickInputCommands(deps: QuickOpenDeps = defaultListDeps): void {
  if (!commands.has("workbench.palette"))
    commands.register("workbench.palette", {
      id: "workbench.palette",
      title: "Show All Commands",
      keybinding: "Ctrl+Shift+P",
      run: () => void openPalette(),
    });
  if (!commands.has("workbench.quickOpen"))
    commands.register("workbench.quickOpen", {
      id: "workbench.quickOpen",
      title: "Go to File…",
      keybinding: "Ctrl+P",
      run: () => void openQuickOpen(deps),
    });
}
