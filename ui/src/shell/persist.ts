// The layout lives in the core (`$STATE/yantt/layouts.json`, per vault). localStorage
// ("yantt.layout.v1") is the fallback outside Tauri and the source of a one-time migration.
import { dispatch } from "../ipc";

export const STORAGE_KEY = "yantt.layout.v1";

export interface StoredLayout {
  version: 1;
  dockview: unknown;
  hidden: { left: boolean; right: boolean; bottom: boolean };
  /** Time (ms since the epoch) the layout was saved; set by the saver. */
  savedAt?: number;
}

export function serialise(dockviewJson: unknown, hidden: StoredLayout["hidden"]): string {
  const s: StoredLayout = { version: 1, dockview: dockviewJson, hidden };
  return JSON.stringify(s);
}

export function parse(text: string | null): StoredLayout | null {
  if (text === null) return null;
  let v: unknown;
  try {
    v = JSON.parse(text);
  } catch {
    return null;
  }
  return parseValue(v);
}

export function parseValue(v: unknown): StoredLayout | null {
  if (typeof v !== "object" || v === null) return null;
  const o = v as Record<string, unknown>;
  if (o.version !== 1 || o.dockview === undefined || o.dockview === null) return null;
  const h = o.hidden as Record<string, unknown> | null | undefined;
  if (typeof h !== "object" || h === null) return null;
  if (typeof h.left !== "boolean" || typeof h.right !== "boolean" || typeof h.bottom !== "boolean") {
    return null;
  }
  const out: StoredLayout = { version: 1, dockview: o.dockview, hidden: { left: h.left, right: h.right, bottom: h.bottom } };
  if (typeof o.savedAt === "number" && Number.isFinite(o.savedAt)) out.savedAt = o.savedAt;
  return out;
}

/** The localStorage fallback: `{ts, layout}`; a bare layout (older format) counts as ts 0. */
function parseLocal(raw: string | null): { ts: number; layout: StoredLayout } | null {
  if (raw === null) return null;
  let v: unknown;
  try {
    v = JSON.parse(raw);
  } catch {
    return null;
  }
  if (typeof v === "object" && v !== null && "layout" in v) {
    const o = v as { ts?: unknown; layout: unknown };
    const layout = parseValue(o.layout);
    if (!layout) return null;
    return { ts: typeof o.ts === "number" ? o.ts : 0, layout };
  }
  const layout = parseValue(v);
  return layout ? { ts: layout.savedAt ?? 0, layout } : null;
}

/** The layout commands of the core. */
export interface LayoutBackend {
  get(): Promise<{ current: unknown; names: string[] }>;
  /** `name` null saves the current layout. */
  save(name: string | null, layout: unknown): Promise<void>;
  load(name: string): Promise<unknown>;
  remove(name: string): Promise<void>;
}

export const coreBackend: LayoutBackend = {
  async get() {
    const r = await dispatch({ type: "getLayouts" });
    if (r.type !== "layouts") throw new Error(`unexpected reply: ${r.type}`);
    return r.data;
  },
  async save(name, layout) {
    await dispatch({ type: "saveLayout", data: { name, layout } });
  },
  async load(name) {
    const r = await dispatch({ type: "loadLayout", data: { name } });
    if (r.type !== "layout") throw new Error(`unexpected reply: ${r.type}`);
    return r.data.layout;
  },
  async remove(name) {
    await dispatch({ type: "deleteLayout", data: { name } });
  },
};

export type KeyValueStore = Pick<Storage, "getItem" | "setItem" | "removeItem">;

export function browserStore(): KeyValueStore | null {
  try {
    return localStorage;
  } catch {
    return null;
  }
}

function tryStore<T>(f: () => T): T | null {
  try {
    return f();
  } catch {
    return null;
  }
}

/**
 * The current layout at startup. The core wins; with none there, a layout in
 * localStorage is moved to the core once (the key is removed after the core
 * accepted it). Without a usable core (no Tauri, no vault) localStorage is read.
 * `hadData` tells whether anything was stored, valid or not.
 */
export async function loadCurrent(
  be: LayoutBackend,
  store: KeyValueStore | null,
): Promise<{ stored: StoredLayout | null; hadData: boolean }> {
  let core: unknown = null;
  let coreOk = true;
  try {
    core = (await be.get()).current ?? null;
  } catch {
    coreOk = false;
  }
  const raw = store ? tryStore(() => store.getItem(STORAGE_KEY)) : null;
  const local = parseLocal(raw);
  if (core !== null) {
    const coreLayout = parseValue(core);
    // A failed core save left a newer layout in localStorage: it wins and goes back to the core.
    if (coreOk && local && local.ts > (coreLayout?.savedAt ?? 0)) {
      try {
        await be.save(null, local.layout);
        tryStore(() => store?.removeItem(STORAGE_KEY));
      } catch {
        /* keep the key; try again next start */
      }
      return { stored: local.layout, hadData: true };
    }
    return { stored: coreLayout, hadData: true };
  }
  const stored = local?.layout ?? null;
  if (coreOk && raw !== null) {
    if (stored) {
      try {
        await be.save(null, stored);
        tryStore(() => store?.removeItem(STORAGE_KEY));
      } catch {
        /* keep the key; try again next start */
      }
    } else tryStore(() => store?.removeItem(STORAGE_KEY));
  }
  return { stored, hadData: raw !== null };
}

export interface LayoutSaver {
  schedule(snapshot: () => StoredLayout): void;
  cancel(): void;
}

/** Saves the current layout `delayMs` after the last `schedule`; a failing core falls back to localStorage. */
export function createLayoutSaver(be: LayoutBackend, store: KeyValueStore | null, delayMs = 500): LayoutSaver {
  let timer: ReturnType<typeof setTimeout> | undefined;
  return {
    schedule(snapshot) {
      clearTimeout(timer);
      timer = setTimeout(() => {
        let value: StoredLayout;
        try {
          value = { ...snapshot(), savedAt: Date.now() };
        } catch {
          return;
        }
        be.save(null, value).catch(() => {
          tryStore(() => store?.setItem(STORAGE_KEY, JSON.stringify({ ts: value.savedAt, layout: value })));
        });
      }, delayMs);
    },
    cancel() {
      clearTimeout(timer);
    },
  };
}
