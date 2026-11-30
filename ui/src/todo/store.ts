import type { Cmd, Reply, TodoGroup, TodoItem, TodoQuery, TodoRef, TodoRemoved, TodoSettings, TodoWrite } from "../gen";
import { dispatch, onCoreEvent } from "../ipc";
import { onVaultChange } from "../app-state";
import { toast, toastAction, toastError } from "../shell/toast";
import { DEFAULT_SETTINGS, errKind, errMessage, firstOf, itemKey, parseDuplicate, type Filter } from "./model";
import { setTodoSettings } from "./settings";

export interface Loaded {
  groups: TodoGroup[];
  settings: TodoSettings;
  items: TodoItem[];
  today: string;
  indexing: boolean;
}

export interface TodoDeps {
  load(includeNotes: boolean): Promise<Loaded>;
  write(cmd: Cmd): Promise<TodoWrite>;
  parseDate(input: string): Promise<{ date: string | null; today: string }>;
}

const unexpected = (r: Reply): Error => new Error(`unexpected reply: ${r.type}`);

const ALL: TodoQuery = { groups: [], statuses: [], today: false, open: false, text: null, scheduledBefore: null, dueBefore: null, includeNotes: false };

export const defaultTodoDeps: TodoDeps = {
  async load(includeNotes) {
    const g = await dispatch({ type: "todoGroups" });
    if (g.type !== "todoGroups") throw unexpected(g);
    const l = await dispatch({ type: "todoList", data: { query: { ...ALL, includeNotes } } });
    if (l.type !== "todos") throw unexpected(l);
    return { groups: g.data.groups, settings: g.data.settings, items: l.data.items, today: l.data.today, indexing: g.data.indexing || l.data.indexing };
  },
  async write(cmd) {
    const r = await dispatch(cmd);
    if (r.type !== "todoWritten") throw unexpected(r);
    return r.data.write;
  },
  async parseDate(input) {
    const r = await dispatch({ type: "todoParseDate", data: { input } });
    if (r.type !== "todoDate") throw unexpected(r);
    return r.data;
  },
};

const PREF_KEY = "yantt.tasks.view";

interface Prefs {
  filter: Filter;
  group: string | null;
  notes: boolean | null;
}

function loadPrefs(): Prefs {
  try {
    const v = JSON.parse(localStorage.getItem(PREF_KEY) ?? "null") as Partial<Prefs> | null;
    if (v) return { filter: v.filter === "open" || v.filter === "all" ? v.filter : "today", group: typeof v.group === "string" ? v.group : null, notes: typeof v.notes === "boolean" ? v.notes : null };
  } catch {
    /* no storage */
  }
  return { filter: "today", group: null, notes: null };
}

const refOf = (i: TodoItem): TodoRef => ({ path: i.path, id: i.id, line: i.line, key: i.key });

/** The task list as the Tasks view, the status pill and the commands see it. */
export class TodoStore {
  groups: TodoGroup[] = [];
  settings: TodoSettings = DEFAULT_SETTINGS;
  items: TodoItem[] = [];
  today = "";
  indexing = false;
  loaded = false;
  filter: Filter;
  /** Group filter (a group id) or null for all groups. */
  group: string | null;
  private notes: boolean | null;
  private readonly subs = new Set<() => void>();
  private busy: Promise<void> | null = null;
  private again = false;
  private offs: Array<() => void> = [];
  private timer: ReturnType<typeof setTimeout> | null = null;

  constructor(private readonly deps: TodoDeps = defaultTodoDeps) {
    const p = loadPrefs();
    this.filter = p.filter;
    this.group = p.group;
    this.notes = p.notes;
  }

  get showNotes(): boolean {
    return this.notes ?? this.settings.showNoteTasks;
  }

  subscribe(f: () => void): () => void {
    this.subs.add(f);
    return () => void this.subs.delete(f);
  }

  private notify(): void {
    for (const f of [...this.subs]) f();
  }

  private save(): void {
    try {
      localStorage.setItem(PREF_KEY, JSON.stringify({ filter: this.filter, group: this.group, notes: this.notes } satisfies Prefs));
    } catch {
      /* no storage */
    }
  }

  /** Starts following the index (and the date). Idempotent. */
  start(): void {
    if (this.offs.length) return;
    this.offs.push(
      onCoreEvent((e) => {
        if (e.type === "indexChanged") void this.refresh();
      }),
      onVaultChange(() => void this.refresh()),
    );
    this.armMidnight();
    void this.refresh();
  }

  stop(): void {
    for (const f of this.offs.splice(0)) f();
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
  }

  /** Re-reads at the next local midnight (Today changes), and again after that. */
  private armMidnight(): void {
    const now = new Date();
    const next = new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1, 0, 0, 1);
    this.timer = setTimeout(() => {
      void this.refresh();
      this.armMidnight();
    }, Math.max(1000, next.getTime() - now.getTime()));
  }

  /** Reads groups and tasks again; calls overlap-free (a call during a read schedules one more). */
  refresh(): Promise<void> {
    if (this.busy) {
      this.again = true;
      return this.busy;
    }
    const run = async (): Promise<void> => {
      do {
        this.again = false;
        try {
          const l = await this.deps.load(this.showNotes);
          this.groups = l.groups;
          this.settings = l.settings;
          this.items = l.items;
          this.today = l.today;
          this.indexing = l.indexing;
          this.loaded = true;
          setTodoSettings(l.settings);
        } catch {
          // No vault or no backend yet: keep what we have.
        }
        this.notify();
      } while (this.again);
    };
    this.busy = run().finally(() => {
      this.busy = null;
    });
    return this.busy;
  }

  setFilter(f: Filter): void {
    if (f === this.filter) return;
    this.filter = f;
    this.save();
    this.notify();
  }

  setGroup(id: string | null): void {
    this.group = id;
    this.save();
    this.notify();
  }

  setShowNotes(on: boolean): void {
    this.notes = on;
    this.save();
    void this.refresh();
  }

  /** Open tasks of Today that are not tasks of ordinary notes (the status pill's count). */
  todayCount(): number {
    return this.items.filter((i) => i.today && i.category !== "done" && !i.noteTask).length;
  }

  statusColour(name: string): string {
    return this.settings.statuses.find((s) => s.name === name)?.color ?? "gray";
  }

  groupName(id: string): string {
    return this.groups.find((g) => g.id === id)?.name ?? id;
  }

  // ------------------------------------------------------------ writes

  /** The task as it is now (after a stale answer): by id, else the only one with the same text and fields. */
  private fresh(old: TodoItem): TodoItem | null {
    if (old.id) return this.items.find((i) => i.id === old.id) ?? null;
    const same = this.items.filter((i) => i.path === old.path && i.key === old.key);
    return same.length === 1 ? same[0]! : null;
  }

  /**
   * Runs the write for `item`. A stale file hash is answered once by re-reading and trying
   * again on the task as it is now; a second failure is shown as a conflict. Errors are
   * toasted here; resolves to null on any failure.
   */
  async run(item: TodoItem, build: (i: TodoItem) => Cmd): Promise<TodoWrite | null> {
    try {
      return await this.settle(await this.attempt(item, build));
    } catch (e) {
      return this.fail(e);
    }
  }

  private async attempt(item: TodoItem, build: (i: TodoItem) => Cmd): Promise<TodoWrite> {
    try {
      return await this.deps.write(build(item));
    } catch (e) {
      if (!/^stale/.test(errMessage(e))) throw e;
      await this.refresh();
      const f = this.fresh(item);
      if (!f) throw new Error("conflict: the task changed on disk; it was not touched");
      try {
        return await this.deps.write(build(f));
      } catch (e2) {
        if (/^stale/.test(errMessage(e2))) throw new Error("conflict: the task keeps changing on disk; try again");
        throw e2;
      }
    }
  }

  private async settle(w: TodoWrite): Promise<TodoWrite> {
    await this.refresh();
    return w;
  }

  private fail(e: unknown): null {
    const msg = errMessage(e);
    if (errKind(e) === "duplicate") {
      void this.refresh();
      this.duplicateToast(msg);
    } else toastError(msg.replace(/^(conflict|invalid|io|not found): /, ""));
    return null;
  }

  /** Toast "duplicate in <group>" with the action that removes the old copy. */
  duplicateToast(message: string): void {
    const d = parseDuplicate(message);
    const named = d ? message.replace(`duplicate in ${d.group}:`, `duplicate in ${this.groupName(d.group)}:`) : message;
    toastAction(named.replace(/, remove the old copy$/, ""), { label: "Remove duplicate", run: () => void this.removeDuplicate(d) }, { error: true });
  }

  /** Deletes the copy of the duplicated task that is not in the target group (the one a move left behind). */
  async removeDuplicate(d: { group: string; id: string } | null): Promise<boolean> {
    if (!d) {
      toastError("Cannot tell which task is duplicated.", "Remove the old copy by hand.");
      return false;
    }
    await this.refresh();
    const old = this.items.find((i) => i.id === d.id && i.group !== d.group);
    if (!old) {
      toast("The duplicate is already gone");
      return false;
    }
    const w = await this.run(old, (i) => ({ type: "todoDelete", data: { target: { path: i.path, id: d.id, line: null, key: null }, expect: i.fileHash } }));
    if (w) toast("Removed the duplicate");
    return !!w;
  }

  /** Sets the status and offers Undo (D101); `undo: false` for the undo itself. */
  async setStatus(i: TodoItem, status: string, opts: { undo?: boolean } = {}): Promise<TodoWrite | null> {
    const before = i.status;
    const w = await this.run(i, (t) => ({ type: "todoSetStatus", data: { target: refOf(t), expect: t.fileHash, status } }));
    if (w && opts.undo !== false && before !== status) {
      const done = this.settings.statuses.find((s) => s.name === status)?.category === "done";
      const text = i.text.length > 40 ? `${i.text.slice(0, 39)}…` : i.text;
      toastAction(done ? `Done: ${text}` : `${text}: ${status}`, { label: "Undo", run: () => void this.undoStatus(w, before) }, { ms: 8000 });
    }
    return w;
  }

  /** The undo of a status change: the task as the write left it gets the old status back. */
  private async undoStatus(w: TodoWrite, status: string): Promise<void> {
    await this.refresh();
    const now = this.items.find((t) => (w.id ? t.id === w.id : t.path === w.path && t.line === w.line));
    if (!now) {
      toastError("The task is gone; nothing to undo.");
      return;
    }
    await this.setStatus(now, status, { undo: false });
  }

  /** Done tasks go to the first open status, others to the first done status. */
  toggleDone(i: TodoItem): Promise<TodoWrite | null> {
    const target = i.category === "done" ? firstOf(this.settings, "open") : firstOf(this.settings, "done");
    if (!target) {
      toastError("No status to switch to.", "Check the [todo] statuses in .notes.toml.");
      return Promise.resolve(null);
    }
    return this.setStatus(i, target.name);
  }

  /**
   * Previous or next status in menu order among the statuses that are not done (wraps inside
   * them, never into done: finishing a task is Space; ux3#3). A done task is not cycled.
   */
  cycleStatus(i: TodoItem, step: 1 | -1): Promise<TodoWrite | null> {
    const names = this.settings.statuses.filter((s) => s.category !== "done").map((s) => s.name);
    const at = names.indexOf(i.status);
    if (at < 0 || names.length < 2) {
      toast(i.category === "done" ? "Done tasks keep their status; Space reopens" : "No other status to cycle to");
      return Promise.resolve(null);
    }
    return this.setStatus(i, names[(at + step + names.length) % names.length]!);
  }

  /** `scheduled` / `due`: a date word, `none` to clear, undefined to keep. Offers Undo. */
  async schedule(i: TodoItem, d: { scheduled?: string; due?: string }, opts: { undo?: boolean } = {}): Promise<TodoWrite | null> {
    const old = { scheduled: i.scheduled, due: i.due };
    const w = await this.run(i, (t) => ({ type: "todoSchedule", data: { target: refOf(t), expect: t.fileHash, scheduled: d.scheduled ?? null, due: d.due ?? null } }));
    if (w && opts.undo !== false) {
      const back = { ...(d.scheduled !== undefined ? { scheduled: old.scheduled ?? "none" } : {}), ...(d.due !== undefined ? { due: old.due ?? "none" } : {}) };
      const what = d.scheduled !== undefined ? (d.scheduled === "none" ? "Schedule cleared" : "Scheduled") : d.due === "none" ? "Due date cleared" : "Due date set";
      toastAction(what, { label: "Undo", run: () => void this.undoSchedule(w, back) }, { ms: 8000 });
    }
    return w;
  }

  private async undoSchedule(w: TodoWrite, back: { scheduled?: string; due?: string }): Promise<void> {
    await this.refresh();
    const now = this.items.find((t) => (w.id ? t.id === w.id : t.path === w.path && t.line === w.line));
    if (!now) {
      toastError("The task is gone; nothing to undo.");
      return;
    }
    await this.schedule(now, back, { undo: false });
  }

  edit(i: TodoItem, text: string): Promise<TodoWrite | null> {
    return this.run(i, (t) => ({ type: "todoEdit", data: { target: refOf(t), expect: t.fileHash, text } }));
  }

  async move(i: TodoItem, group: string): Promise<TodoWrite | null> {
    const w = await this.run(i, (t) => ({ type: "todoMove", data: { target: refOf(t), expect: t.fileHash, group, top: false } }));
    if (w) toast(`Moved to ${this.groupName(group)}`);
    return w;
  }

  /** Deletes and offers Undo, which puts the exact lines back where they were. */
  async remove(i: TodoItem): Promise<boolean> {
    const w = await this.run(i, (t) => ({ type: "todoDelete", data: { target: refOf(t), expect: t.fileHash } }));
    if (!w) return false;
    const r = w.removedBlock;
    const undo = (): void => void (r ? this.restore(w, r) : this.add({ text: i.text, group: i.group, status: i.status, scheduled: i.scheduled, due: i.due }));
    toastAction("Task deleted", { label: "Undo", run: undo }, { ms: 8000 });
    return true;
  }

  /** The undo of a delete: the removed lines go back to their line (or near it if the file changed). */
  private async restore(del: TodoWrite, r: TodoRemoved): Promise<void> {
    try {
      const w = await this.deps.write({ type: "todoInsertAt", data: { path: del.path, expect: del.hash, line: r.line, block: r.block, afterId: r.afterId } });
      await this.refresh();
      if (w.line !== r.line) toast("The file changed: the task is back near its old place");
    } catch (e) {
      this.fail(e);
    }
  }

  // ------------------------------------------------------------ groups

  /** Creates the group file `todos/<slug>.md` (type: todos); resolves to the group id or null. */
  async createGroup(name: string): Promise<string | null> {
    const w = await this.groupWrite({ type: "todoGroupCreate", data: { name } });
    return w ? (w.path.split("/").pop() ?? "").replace(/\.md$/, "") : null;
  }

  async renameGroup(group: string, name: string): Promise<boolean> {
    return (await this.groupWrite({ type: "todoGroupRename", data: { group, name, expect: null } })) !== null;
  }

  async deleteGroup(group: string): Promise<boolean> {
    const w = await this.groupWrite({ type: "todoGroupDelete", data: { group } });
    if (w && this.group === group) this.setGroup(null);
    return w !== null;
  }

  private async groupWrite(cmd: Cmd): Promise<TodoWrite | null> {
    try {
      const w = await this.deps.write(cmd);
      await this.refresh();
      return w;
    } catch (e) {
      return this.fail(e);
    }
  }

  async add(a: { text: string; group?: string | null; status?: string | null; scheduled?: string | null; due?: string | null }): Promise<TodoWrite | null> {
    try {
      const w = await this.deps.write({ type: "todoAdd", data: { text: a.text, group: a.group ?? null, status: a.status ?? null, scheduled: a.scheduled ?? null, due: a.due ?? null, top: false } });
      await this.refresh();
      return w;
    } catch (e) {
      return this.fail(e);
    }
  }

  /** The row to select after a write (the block id may have been added). */
  keyAfter(w: TodoWrite): string {
    return w.id ?? `${w.path}:${w.line}`;
  }

  find(key: string): TodoItem | undefined {
    return this.items.find((i) => itemKey(i) === key);
  }

  /** The date parser (the core's, one implementation). */
  dateDeps(): Pick<TodoDeps, "parseDate"> {
    return this.deps;
  }
}

let shared: TodoStore | null = null;

/** The app-wide store (created on first use). */
export function todoStore(): TodoStore {
  return (shared ??= new TodoStore());
}

/** Test hook. */
export function setTodoStore(s: TodoStore | null): void {
  shared?.stop();
  shared = s;
}
