import type { ChangeOrigin } from "../gen/ChangeOrigin";
import type { ChangedNote } from "../gen/ChangedNote";
import { onVaultChange } from "../app-state";
import { allControllers, onControllersChange } from "../editor/controllers";
import { onOverwrittenChange, overwrittenList, type Overwritten } from "../editor/overwritten";
import { listMarks, onMarksChange, removeMarks } from "../editor/marks";
import { dispatch, onCoreEvent } from "../ipc";
import { relativeTime } from "../util/time";

/** One thing that changed since the user looked: a hunk of an open note, or a closed note's first changed line. */
export interface ChangeRow {
  path: string;
  origin: ChangeOrigin;
  /** Unix ms. */
  at: number;
  /** 1-based first changed line. */
  line: number;
  snippet: string;
}

/** The changes of one note, newest first. */
export interface ChangeGroup {
  path: string;
  /** The note is open in an editor (its changes are marks there). */
  open: boolean;
  rows: ChangeRow[];
  /** Time of the newest row. */
  at: number;
}

export interface ChangesDeps {
  changed(): Promise<{ notes: ChangedNote[]; indexing: boolean }>;
  markSeen(path: string): Promise<void>;
}

export const defaultChangesDeps: ChangesDeps = {
  async changed() {
    const r = await dispatch({ type: "changedNotes" });
    if (r.type !== "changedNotes") throw new Error(`unexpected reply: ${r.type}`);
    return r.data;
  },
  async markSeen(path) {
    await dispatch({ type: "markSeen", data: { path } });
  },
};

/** "claude-code", "git pull", "an external process": who made the change (an unknown writer is never named). */
export function sourceName(o: ChangeOrigin): string {
  switch (o.kind) {
    case "git":
      return `git ${o.op ?? "pull"}`;
    case "reload":
      return "reload";
    case "local":
      return "you";
    default:
      return o.client ?? "an external process";
  }
}

/** "claude-code · 2 minutes ago" (the time is left out when unknown). */
export function sourceWhen(o: ChangeOrigin, at: number, nowMs: number = Date.now()): string {
  return at > 0 ? `${sourceName(o)} · ${relativeTime(at / 1000, nowMs)}` : sourceName(o);
}

const SNIPPET_MAX = 120;

/** Rows for the marks that still await the user in the open notes. */
function openGroups(): ChangeGroup[] {
  const out: ChangeGroup[] = [];
  for (const c of allControllers()) {
    const state = c.view.state;
    const rows: ChangeRow[] = [];
    for (const m of listMarks(state)) {
      if (m.fading) continue;
      const line = state.doc.lineAt(m.from);
      const origin = m.info?.origin ?? { kind: "external", op: null, client: null, at: 0 };
      rows.push({ path: c.path, origin, at: m.info?.at ?? origin.at, line: line.number, snippet: line.text.trim().slice(0, SNIPPET_MAX) });
    }
    if (rows.length) out.push({ path: c.path, open: true, rows, at: Math.max(...rows.map((r) => r.at)) });
  }
  return out;
}

type Listener = () => void;

/** Changes since the user looked: marks of the open notes plus closed notes the core reports. */
export class ChangesStore {
  private core: ChangedNote[] = [];
  private current: ChangeGroup[] = [];
  private readonly listeners = new Set<Listener>();
  private seq = 0;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private offs: (() => void)[] = [];

  constructor(private readonly deps: ChangesDeps = defaultChangesDeps) {}

  /** The groups, newest first. */
  groups(): ChangeGroup[] {
    return this.current;
  }

  /** Agent texts that "Keep mine" overwrote, newest first (each also kept as a conflict copy). */
  overwritten(): readonly Overwritten[] {
    return overwrittenList();
  }

  /** Paths with changes and what changed them (Explorer dots). */
  byPath(): Map<string, ChangeGroup> {
    return new Map(this.current.map((g) => [g.path, g]));
  }

  /** Number of notes with changes. */
  count(): number {
    return this.current.length;
  }

  subscribe(f: Listener): () => void {
    this.listeners.add(f);
    return () => void this.listeners.delete(f);
  }

  /** Recomputes the open notes' part from their marks (cheap; no core call). */
  recompute(): void {
    const open = new Set(allControllers().map((c) => c.path));
    const closed: ChangeGroup[] = this.core
      .filter((n) => !open.has(n.path))
      .map((n) => ({ path: n.path, open: false, rows: [{ path: n.path, origin: n.origin, at: n.at, line: n.line, snippet: n.snippet }], at: n.at }));
    const next = [...openGroups(), ...closed].sort((a, b) => b.at - a.at || a.path.localeCompare(b.path));
    for (const g of next) g.rows.sort((a, b) => a.line - b.line);
    const same = JSON.stringify(next) === JSON.stringify(this.current);
    this.current = next;
    if (!same) for (const f of [...this.listeners]) f();
  }

  /** Asks the core for the closed notes that changed, then recomputes. */
  async refresh(): Promise<void> {
    const seq = ++this.seq;
    try {
      const r = await this.deps.changed();
      if (seq !== this.seq) return;
      this.core = r.indexing ? [] : r.notes;
    } catch {
      if (seq !== this.seq) return;
      this.core = [];
    }
    this.recompute();
  }

  /** Refreshes soon (bursts of events become one call). */
  refreshSoon(ms = 250): void {
    clearTimeout(this.timer);
    this.timer = setTimeout(() => void this.refresh(), ms);
  }

  /** "Keep all": marks every change of the note as seen. */
  async keepAll(path: string): Promise<void> {
    const open = allControllers().find((c) => c.path === path);
    if (open) {
      removeMarks(open.view, listMarks(open.view.state).map((m) => m.id));
    } else {
      await this.deps.markSeen(path);
      this.core = this.core.filter((n) => n.path !== path);
    }
    this.recompute();
  }

  /** Follows marks, editors and core events (idempotent). */
  start(): void {
    if (this.offs.length) return;
    this.offs.push(
      onMarksChange(() => this.recompute()),
      onOverwrittenChange(() => {
        for (const f of [...this.listeners]) f();
      }),
      onControllersChange(() => {
        this.recompute();
        this.refreshSoon();
      }),
      onCoreEvent((e) => {
        if (e.type === "indexChanged" || e.type === "docChanged") this.refreshSoon();
      }),
      onVaultChange(() => this.refreshSoon(0)),
    );
    void this.refresh();
  }

  stop(): void {
    for (const f of this.offs) f();
    this.offs = [];
    clearTimeout(this.timer);
  }
}

let shared: ChangesStore | null = null;

/** The app-wide store (created and started on first use). */
export function changesStore(): ChangesStore {
  if (!shared) {
    shared = new ChangesStore();
    shared.start();
  }
  return shared;
}

/** Test hook: replaces the app-wide store. */
export function setChangesStore(s: ChangesStore | null): void {
  shared?.stop();
  shared = s;
}

/**
 * Marks the rows of `root` (elements with `data-path`) whose note has changes: class
 * `y-changed` (an Explorer dot) and a tooltip that names the source. Only attributes
 * change, so it is safe to call from a mutation observer of the same subtree.
 */
export function decorateChanged(root: HTMLElement, byPath: Map<string, ChangeGroup>, nowMs: number = Date.now()): void {
  for (const row of root.querySelectorAll<HTMLElement>("[data-path]")) {
    const g = row.dataset.dir ? undefined : byPath.get(row.dataset.path!);
    row.classList.toggle("y-changed", !!g);
    if (g) {
      const top = g.rows.reduce((a, b) => (b.at > a.at ? b : a));
      const text = `Changed by ${sourceName(top.origin)}${top.at > 0 ? ` · ${relativeTime(top.at / 1000, nowMs)}` : ""}`;
      row.dataset.changedBy = text;
      row.title = `${row.dataset.path} — ${text}`;
      row.setAttribute("aria-description", text);
    } else if (row.dataset.changedBy) {
      delete row.dataset.changedBy;
      row.title = row.dataset.path ?? "";
      row.removeAttribute("aria-description");
    }
  }
}
