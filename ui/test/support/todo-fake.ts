import type { Cmd, TodoGroup, TodoItem, TodoSettings, TodoWrite } from "../../src/gen";
import { DEFAULT_SETTINGS } from "../../src/todo/model";
import type { Loaded, TodoDeps } from "../../src/todo/store";

export const TODAY = "2026-11-29";

export const SETTINGS: TodoSettings = {
  ...DEFAULT_SETTINGS,
  statuses: [
    { name: "open", category: "open", color: "gray", key: "o" },
    { name: "in-progress", category: "active", color: "blue", key: "i" },
    { name: "waiting", category: "active", color: "orange", key: "w" },
    { name: "done", category: "done", color: "green", key: "d" },
  ],
};

export function item(over: Partial<TodoItem> & { text: string }): TodoItem {
  const path = over.path ?? `todos/${over.group ?? "inbox"}.md`;
  return {
    path,
    line: 3,
    group: "inbox",
    status: "open",
    category: "open",
    id: null,
    scheduled: null,
    due: null,
    doneDate: null,
    fields: [],
    subtasks: null,
    today: false,
    overdue: false,
    fileHash: `h-${path}`,
    key: `k-${over.text}`,
    noteTask: false,
    ...over,
  } as TodoItem;
}

export function group(id: string, name: string, open = 0): TodoGroup {
  return { id, name, path: `todos/${id}.md`, color: null, open, done: 0, hash: `h-todos/${id}.md` };
}

const iso = (i: number): string => new Date(Date.UTC(2026, 10, 29 + i)).toISOString().slice(0, 10);

/** An in-memory task backend answering like the core (enough for the UI tests). */
export class FakeTodo implements TodoDeps {
  items: TodoItem[] = [];
  groups: TodoGroup[] = [group("inbox", "Inbox"), group("paper", "Paper")];
  settings = SETTINGS;
  writes: Cmd[] = [];
  loads = 0;
  /** Fails the next n writes with a stale error. */
  stale = 0;
  /** Fails the next write with this error. */
  failWith: unknown = null;
  /** Where the next todoInsertAt says it landed (default: the requested line). */
  landsAt: number | null = null;
  private seq = 0;

  constructor(items: TodoItem[] = []) {
    this.items = items;
  }

  async load(includeNotes: boolean): Promise<Loaded> {
    this.loads++;
    return { groups: this.groups, settings: this.settings, items: this.items.filter((i) => includeNotes || !i.noteTask), today: TODAY, indexing: false };
  }

  async parseDate(input: string): Promise<{ date: string | null; today: string }> {
    const w = input.trim().toLowerCase();
    const map: Record<string, string> = { today: iso(0), tomorrow: iso(1), mon: iso(1), "+1w": iso(7), "+3d": iso(3) };
    return { date: /^\d{4}-\d{2}-\d{2}$/.test(w) ? w : (map[w] ?? null), today: TODAY };
  }

  private find(ref: { path: string | null; id: string | null; line: number | null }): TodoItem {
    const i = this.items.find((x) => (ref.id ? x.id === ref.id : x.path === ref.path && x.line === ref.line));
    if (!i) throw { kind: "notFound", message: "not found: task" };
    return i;
  }

  async write(cmd: Cmd): Promise<TodoWrite> {
    this.writes.push(cmd);
    if (this.failWith) {
      const e = this.failWith;
      this.failWith = null;
      throw e;
    }
    if (this.stale > 0) {
      this.stale--;
      throw { kind: "io", message: "stale: current=abc" };
    }
    const out = (i: TodoItem): TodoWrite => ({ path: i.path, hash: i.fileHash, line: i.line, id: i.id, changed: true, written: [i.path], removed: [], removedBlock: null });
    switch (cmd.type) {
      case "todoSetStatus": {
        const i = this.find(cmd.data.target);
        const s = this.settings.statuses.find((x) => x.name === cmd.data.status)!;
        i.status = s.name;
        i.category = s.category;
        i.id ??= `t-${String(++this.seq).padStart(6, "a")}`;
        return out(i);
      }
      case "todoSchedule": {
        const i = this.find(cmd.data.target);
        const d = async (v: string | null): Promise<string | null | undefined> => (v === null ? undefined : v === "none" ? null : (await this.parseDate(v)).date);
        const s = await d(cmd.data.scheduled);
        const du = await d(cmd.data.due);
        if (s !== undefined) i.scheduled = s;
        if (du !== undefined) i.due = du;
        return out(i);
      }
      case "todoEdit": {
        const i = this.find(cmd.data.target);
        i.text = cmd.data.text;
        return out(i);
      }
      case "todoDelete": {
        const i = this.find(cmd.data.target);
        this.items = this.items.filter((x) => x !== i);
        return { ...out(i), removedBlock: { line: i.line, block: [`- [ ] ${i.text}`, "  continuation"], afterId: "t-prev" } };
      }
      case "todoInsertAt": {
        const it = item({ text: cmd.data.block[0]!.replace(/^- \[.\] /, ""), path: cmd.data.path, line: cmd.data.line });
        this.items.push(it);
        const w = out(it);
        return this.landsAt === null ? w : { ...w, line: this.landsAt };
      }
      case "todoMove": {
        const i = this.find(cmd.data.target);
        i.group = cmd.data.group;
        i.path = `todos/${cmd.data.group}.md`;
        return out(i);
      }
      case "todoAdd": {
        const g = cmd.data.group ?? "inbox";
        const it = item({ text: cmd.data.text, group: g, status: cmd.data.status ?? "open", scheduled: cmd.data.scheduled ? (await this.parseDate(cmd.data.scheduled)).date : null, due: cmd.data.due ? (await this.parseDate(cmd.data.due)).date : null, line: 10 + this.items.length });
        this.items.push(it);
        return out(it);
      }
      case "todoGroupCreate": {
        const id = cmd.data.name.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "");
        if (this.groups.some((g) => g.id === id)) throw { kind: "io", message: `conflict: group ${id} exists` };
        this.groups = [...this.groups, group(id, cmd.data.name)];
        return { path: `todos/${id}.md`, hash: `h-todos/${id}.md`, line: 0, id: null, changed: true, written: [`todos/${id}.md`], removed: [], removedBlock: null };
      }
      case "todoGroupRename": {
        this.groups = this.groups.map((g) => (g.id === cmd.data.group ? { ...g, name: cmd.data.name } : g));
        return { path: `todos/${cmd.data.group}.md`, hash: "h", line: 0, id: null, changed: true, written: [], removed: [], removedBlock: null };
      }
      case "todoGroupDelete": {
        this.groups = this.groups.filter((g) => g.id !== cmd.data.group);
        return { path: `todos/${cmd.data.group}.md`, hash: "h", line: 0, id: null, changed: true, written: [], removed: [`todos/${cmd.data.group}.md`], removedBlock: null };
      }
      default:
        throw new Error(`unexpected ${cmd.type}`);
    }
  }
}
