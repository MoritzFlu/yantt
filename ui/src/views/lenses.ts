import type { FacetCount, NoteSummary, SearchHit } from "../gen";
import { dispatch } from "../ipc";
import { invalidateNotes, listFacets, listNotes, type FacetList, type NoteList } from "../notes/cache";
import { openQuickInput } from "../shell/quickinput";
import { existingFirst } from "../shell/pickers";
import { BASE_TYPES } from "../commands/capture";
import { anchorOf, isMenuKey } from "../shell/contextmenu";
import { toast, toastError } from "../shell/toast";
import { relativeTime } from "../util/time";
import { errorText } from "../util/error";

export const LENS_NAMES = ["Folders", "Topics", "Types", "Inbox", "Recent"] as const;
export type Lens = (typeof LENS_NAMES)[number];
export type NoteLens = Exclude<Lens, "Folders">;

export interface LensSearchReply {
  hits: SearchHit[];
  indexing: boolean;
}

export interface LensDeps {
  notes(): Promise<NoteList>;
  facets(): Promise<FacetList>;
  search(query: string, limit: number): Promise<LensSearchReply>;
  /** Sets (or with null deletes) one frontmatter key of a note on disk; `expect` is the file hash. */
  setMeta(path: string, expect: string, key: string, value: string | string[] | null): Promise<void>;
  /** Renames a note (links to it are fixed). */
  move(from: string, to: string, expect: string): Promise<void>;
}

export const defaultLensDeps: LensDeps = {
  notes: listNotes,
  facets: listFacets,
  async search(query, limit) {
    const r = await dispatch({ type: "search", data: { query, limit } });
    if (r.type !== "searchResults") throw new Error(`unexpected reply: ${r.type}`);
    return r.data;
  },
  async setMeta(path, expect, key, value) {
    const r = await dispatch({ type: "setMeta", data: { path, expect, key, value } });
    if (r.type !== "written") throw new Error(`unexpected reply: ${r.type}`);
    invalidateNotes();
  },
  async move(from, to, expect) {
    const r = await dispatch({ type: "move", data: { from, to, expect } });
    if (r.type !== "moved") throw new Error(`unexpected reply: ${r.type}`);
    invalidateNotes();
  },
};

export const RECENT_LIMIT = 50;
const GROUP_LIMIT = 1000;
export const UNTAGGED = "untagged";

const TRIAGE_KEYS: Record<string, string> = { t: "Set type", "#": "Add topic", m: "Move to folder" };
type Triage = "t" | "#" | "m";

export const errText = errorText;

/** A triage write lost the race against a disk change (`stale: ...` / `conflict: ...` from the core). */
export function isStaleError(e: unknown): boolean {
  if (typeof e !== "object" || e === null) return false;
  const { kind, message } = e as { kind?: unknown; message?: unknown };
  return kind === "staleVersion" || (typeof message === "string" && /^(stale|conflict)\b/i.test(message));
}

/** Known values filtered by the typed text; the row that creates the typed text comes last. */
const withFreeText = existingFirst;

/** Task files and templates are infrastructure, not notes of the vault's lenses (D105). */
export function isInfraPath(path: string, type?: string | null): boolean {
  return path.startsWith("todos/") || path.startsWith("templates/") || (type ?? "").toLowerCase() === "todos";
}

const CHEVRON =
  '<svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m9 18 6-6-6-6"/></svg>';

function quoted(v: string): string {
  return `"${v.replace(/"/g, "")}"`;
}

function msg(text: string, level: number): HTMLElement {
  const d = document.createElement("div");
  d.className = "y-muted y-tree-msg";
  d.style.paddingLeft = `${level * 12 + 22}px`;
  d.textContent = text;
  return d;
}

/** The day a note was created: frontmatter `created`, else the day of its last change. */
export function createdDay(n: NoteSummary): string {
  return n.created ?? new Date(n.mtime).toISOString().slice(0, 10);
}

/** The created day as shown: `~` marks an estimate (from git history or the last change). */
export function createdLabel(n: NoteSummary): string {
  return n.created && !n.createdEstimated ? n.created : `~${createdDay(n)}`;
}

/** Inbox order (D106): newest `created` day first, then by path; editing a note does not move it. */
export function inboxOrder(a: NoteSummary, b: NoteSummary): number {
  const da = createdDay(a);
  const db = createdDay(b);
  return da === db ? (a.path < b.path ? -1 : a.path > b.path ? 1 : 0) : da < db ? 1 : -1;
}

/** The Topics / Types / Inbox / Recent views of the Explorer (built from the index). */
export class LensPanel {
  readonly el: HTMLElement;
  private readonly tree: HTMLElement;
  private readonly bar: HTMLElement;
  private lens: NoteLens = "Topics";
  private readonly expanded = new Set<string>();
  private selectedKey: string | null = null;
  private seq = 0;

  constructor(
    parent: HTMLElement,
    private readonly deps: LensDeps,
    private readonly open: (path: string) => void,
    private readonly onMenu: (row: HTMLElement, at: { x: number; y: number }) => void = () => {},
  ) {
    this.el = document.createElement("div");
    this.el.className = "y-lens-panel";
    this.el.hidden = true;
    this.bar = document.createElement("div");
    this.bar.className = "y-triage";
    this.bar.hidden = true;
    for (const [k, label] of Object.entries(TRIAGE_KEYS)) {
      const b = document.createElement("button");
      b.className = "y-triage-btn";
      b.textContent = `${k.toUpperCase()} ${label}`;
      b.dataset.triage = k;
      b.addEventListener("click", () => void this.triage(k as Triage));
      this.bar.append(b);
    }
    this.tree = document.createElement("div");
    this.tree.className = "y-tree";
    this.tree.setAttribute("role", "tree");
    this.el.append(this.bar, this.tree);
    parent.append(this.el);
    this.tree.addEventListener("click", (e) => {
      const row = (e.target as HTMLElement).closest<HTMLElement>('[role="treeitem"]');
      if (row) void this.activate(row);
    });
    this.tree.addEventListener("keydown", (e) => void this.onKey(e));
    this.tree.addEventListener("contextmenu", (e) => {
      const row = (e.target as HTMLElement).closest<HTMLElement>('[role="treeitem"]');
      if (!row?.dataset.path) return;
      e.preventDefault();
      this.select(row);
      this.onMenu(row, { x: e.clientX, y: e.clientY });
    });
  }

  get current(): NoteLens {
    return this.lens;
  }

  async show(lens: NoteLens): Promise<void> {
    if (lens !== this.lens) this.selectedKey = null;
    this.lens = lens;
    this.el.hidden = false;
    await this.refresh();
  }

  hide(): void {
    this.seq++;
    this.el.hidden = true;
  }

  /** Re-reads the index data and redraws the current lens (keeps expanded groups and the selection). */
  async refresh(focus = false): Promise<void> {
    const seq = ++this.seq;
    const hadFocus = focus || this.tree.contains(document.activeElement);
    const before = this.rows();
    const at = before.findIndex((r) => r.dataset.key === this.selectedKey);
    this.bar.hidden = this.lens !== "Inbox";
    let nodes: HTMLElement[];
    try {
      nodes = await this.build();
    } catch (e) {
      nodes = [msg(errorText(e), 0)];
    }
    if (seq !== this.seq) return;
    this.tree.replaceChildren(...nodes);
    const rows = this.rows();
    let sel = rows.find((r) => r.dataset.key === this.selectedKey) ?? null;
    if (!sel && at >= 0 && rows.length > 0) {
      // The selected note left the list (triaged away): select the one that took its place.
      sel = rows[Math.min(at, rows.length - 1)]!;
      this.selectedKey = sel.dataset.key ?? null;
    }
    const tab = sel ?? rows[0];
    if (tab) tab.tabIndex = 0;
    if (sel) sel.setAttribute("aria-selected", "true");
    if (hadFocus) tab?.focus();
  }

  /** Inbox triage of the selected note: T sets the type, # adds a topic, M moves it to a folder. */
  async triage(kind: Triage): Promise<void> {
    const row = this.tree.querySelector<HTMLElement>('[role="treeitem"][aria-selected="true"]');
    const path = row?.dataset.path;
    if (!path) {
      toast("Select a note in the inbox first");
      return;
    }
    let all: NoteSummary[];
    let facets: FacetList;
    try {
      const [n, f] = await Promise.all([this.deps.notes(), this.deps.facets()]);
      if (n.indexing || f.indexing) {
        toast("The index is still being built; try again in a moment");
        return;
      }
      all = n.notes;
      facets = f;
    } catch (e) {
      toastError(`Could not read the note index: ${errText(e)}`, "Try again in a moment.");
      return;
    }
    const note = all.find((n) => n.path === path);
    if (!note) {
      toastError(`${path} is not in the index`, "Refresh the Explorer and select it again.");
      return;
    }
    const run = (p: Promise<void>): void =>
      void p
        .then(() => this.refresh(true))
        .catch((e) => {
          if (isStaleError(e)) {
            invalidateNotes();
            void this.refresh(true);
            toastError("The note changed on disk before your change was written", "Select it again and retry.");
          } else toastError(`Could not apply the change: ${errText(e)}`);
        });
    const pick = (placeholder: string, known: string[], what: string, onPick: (v: string) => void, free: boolean): void => {
      openQuickInput({
        placeholder,
        items: () => known.map((k) => ({ id: k, label: k })),
        isSearch: (q) => free && q.trim() !== "",
        search: (q) => withFreeText(known, q, what),
        onPick: (item) => onPick(item.id),
      });
    };
    if (kind === "t") {
      const types = [...BASE_TYPES, ...facets.types.map((t) => t.name).filter((t) => !BASE_TYPES.includes(t))];
      pick(`Set type of ${note.title}`, types, "type", (v) => run(this.deps.setMeta(note.path, note.hash, "type", v)), false);
    } else if (kind === "#") {
      const have = new Set(note.topics.map((t) => t.toLowerCase()));
      const known = facets.topics.map((t) => t.name).filter((t) => !have.has(t.toLowerCase()));
      pick(
        `Add topic to ${note.title}`,
        known,
        "topic",
        (v) => {
          const t = v.trim().replace(/^#/, "");
          if (!t || have.has(t.toLowerCase())) return;
          run(this.deps.setMeta(note.path, note.hash, "topics", [...note.topics, t]));
        },
        true,
      );
    } else {
      const file = note.path.slice(note.path.lastIndexOf("/") + 1);
      const dirs = [...new Set(all.map((n) => (n.path.includes("/") ? n.path.slice(0, n.path.lastIndexOf("/")) : "")))].filter((d) => d !== "").sort();
      pick(
        `Move ${file} to folder`,
        dirs,
        "folder",
        (v) => {
          const dir = v.trim().replace(/^\/+|\/+$/g, "");
          const to = dir ? `${dir}/${file}` : file;
          if (to !== note.path) run(this.deps.move(note.path, to, note.hash));
        },
        true,
      );
    }
  }

  private rows(): HTMLElement[] {
    return [...this.tree.querySelectorAll<HTMLElement>('[role="treeitem"]')];
  }

  private async build(): Promise<HTMLElement[]> {
    switch (this.lens) {
      case "Topics":
      case "Types": {
        const [f, n] = await Promise.all([this.deps.facets(), this.deps.notes()]);
        if (f.indexing || n.indexing) return [msg("indexing…", 0)];
        return this.groups(this.lens, this.lens === "Topics" ? f.topics : f.types, n.notes);
      }
      case "Inbox": {
        const n = await this.deps.notes();
        if (n.indexing) return [msg("indexing…", 0)];
        const list = n.notes.filter((x) => x.path.startsWith("inbox/") && !isInfraPath(x.path, x.type)).sort(inboxOrder);
        return list.length ? list.map((x) => this.noteRow(x.path, x.title, 1, createdLabel(x))) : [msg("Inbox is empty", 0)];
      }
      case "Recent": {
        const n = await this.deps.notes();
        if (n.indexing) return [msg("indexing…", 0)];
        const list = n.notes.filter((x) => !isInfraPath(x.path, x.type)).sort((a, b) => b.mtime - a.mtime).slice(0, RECENT_LIMIT);
        return list.length ? list.map((x) => this.noteRow(x.path, x.title, 1, relativeTime(x.mtime / 1000))) : [msg("No notes yet", 0)];
      }
    }
  }

  private groups(lens: "Topics" | "Types", counts: FacetCount[], notes: NoteSummary[]): HTMLElement[] {
    const untagged = notes.filter((n) => !isInfraPath(n.path, n.type) && (lens === "Topics" ? n.topics.length === 0 : n.type === null));
    const entries: { name: string; count: number; special: boolean }[] = counts.map((c) => ({ ...c, special: false }));
    if (untagged.length) entries.push({ name: UNTAGGED, count: untagged.length, special: true });
    if (entries.length === 0) return [msg(`No ${lens.toLowerCase()} yet`, 0)];
    return entries.map((g) => {
      const key = `${lens}:${g.special ? "\0" : ""}${g.name}`;
      const wrap = document.createElement("div");
      wrap.className = "y-tree-node";
      const row = this.row(key, 1, g.name, String(g.count));
      row.dataset.group = "1";
      row.setAttribute("aria-expanded", "false");
      row.dataset.facet = g.special ? "" : g.name;
      row.dataset.untagged = g.special ? "1" : "";
      const chev = row.querySelector(".y-tree-chevron")!;
      chev.innerHTML = CHEVRON;
      const group = document.createElement("div");
      group.setAttribute("role", "group");
      wrap.append(row, group);
      if (this.expanded.has(key)) void this.expand(row, notes);
      return wrap;
    });
  }

  private row(key: string, level: number, label: string, badge?: string, detail?: string): HTMLElement {
    const row = document.createElement("div");
    row.setAttribute("role", "treeitem");
    row.setAttribute("aria-level", String(level));
    row.className = "y-tree-row";
    row.tabIndex = -1;
    row.dataset.key = key;
    row.style.paddingLeft = `${(level - 1) * 12 + 4}px`;
    const chev = document.createElement("span");
    chev.className = "y-tree-chevron";
    const name = document.createElement("span");
    name.className = "y-tree-name";
    name.textContent = label;
    row.append(chev, name);
    if (detail) {
      const d = document.createElement("span");
      d.className = "y-tree-detail";
      d.textContent = detail;
      row.append(d);
    }
    if (badge !== undefined) {
      const b = document.createElement("span");
      b.className = "y-badge";
      b.textContent = badge;
      row.append(b);
    }
    return row;
  }

  private noteRow(path: string, title: string, level: number, detail?: string): HTMLElement {
    const row = this.row(`note:${path}`, level, title, undefined, detail);
    row.dataset.path = path;
    row.title = path;
    return row;
  }

  private groupOf(row: HTMLElement): HTMLElement {
    return row.nextElementSibling as HTMLElement;
  }

  private async expand(row: HTMLElement, notes?: NoteSummary[]): Promise<void> {
    if (row.getAttribute("aria-expanded") === "true" && this.groupOf(row).childElementCount > 0) return;
    const key = row.dataset.key!;
    row.setAttribute("aria-expanded", "true");
    this.expanded.add(key);
    const g = this.groupOf(row);
    g.replaceChildren(msg("…", 1));
    let items: { path: string; title: string }[];
    try {
      if (row.dataset.untagged) {
        const all = notes ?? (await this.deps.notes()).notes;
        const topics = this.lens === "Topics";
        items = all.filter((n) => !isInfraPath(n.path, n.type) && (topics ? n.topics.length === 0 : n.type === null));
      } else {
        const q = `${this.lens === "Topics" ? "topic" : "type"}:${quoted(row.dataset.facet!)}`;
        const r = await this.deps.search(q, GROUP_LIMIT);
        if (r.indexing) {
          g.replaceChildren(msg("indexing…", 1));
          return;
        }
        items = r.hits.filter((h) => !isInfraPath(h.path, h.type));
      }
    } catch (e) {
      g.replaceChildren(msg(errorText(e), 1));
      return;
    }
    if (row.getAttribute("aria-expanded") !== "true") return;
    items.sort((a, b) => a.title.localeCompare(b.title));
    g.replaceChildren(...(items.length ? items.map((n) => this.noteRow(n.path, n.title, 2, n.path)) : [msg("Empty", 1)]));
  }

  private collapse(row: HTMLElement): void {
    row.setAttribute("aria-expanded", "false");
    this.expanded.delete(row.dataset.key!);
    this.groupOf(row).replaceChildren();
  }

  private select(row: HTMLElement): void {
    for (const r of this.rows()) {
      r.removeAttribute("aria-selected");
      r.tabIndex = -1;
    }
    this.selectedKey = row.dataset.key ?? null;
    row.setAttribute("aria-selected", "true");
    row.tabIndex = 0;
    row.focus();
  }

  private async activate(row: HTMLElement): Promise<void> {
    this.select(row);
    if (row.dataset.group) {
      if (row.getAttribute("aria-expanded") === "true") this.collapse(row);
      else await this.expand(row);
    } else if (row.dataset.path) this.open(row.dataset.path);
  }

  private async onKey(e: KeyboardEvent): Promise<void> {
    const rows = this.rows();
    if (rows.length === 0) return;
    const cur = this.selectedKey ? (rows.find((r) => r.dataset.key === this.selectedKey) ?? null) : null;
    const i = cur ? rows.indexOf(cur) : -1;
    const go = (n: number): void => {
      e.preventDefault();
      this.select(rows[Math.max(0, Math.min(rows.length - 1, n))]!);
    };
    if (this.lens === "Inbox" && !e.ctrlKey && !e.altKey && !e.metaKey && e.key.toLowerCase() in TRIAGE_KEYS && cur?.dataset.path) {
      e.preventDefault();
      await this.triage(e.key.toLowerCase() as Triage);
      return;
    }
    if (isMenuKey(e) && cur?.dataset.path) {
      e.preventDefault();
      this.onMenu(cur, anchorOf(cur));
      return;
    }
    switch (e.key) {
      case "ArrowDown":
        return go(i + 1);
      case "ArrowUp":
        return go(i < 0 ? 0 : i - 1);
      case "Home":
        return go(0);
      case "End":
        return go(rows.length - 1);
      case "Enter":
        if (cur) {
          e.preventDefault();
          await this.activate(cur);
        }
        return;
      case "ArrowRight":
        if (cur?.dataset.group) {
          e.preventDefault();
          await this.expand(cur);
        }
        return;
      case "ArrowLeft":
        if (cur?.dataset.group && cur.getAttribute("aria-expanded") === "true") {
          e.preventDefault();
          this.collapse(cur);
        }
        return;
    }
  }
}

