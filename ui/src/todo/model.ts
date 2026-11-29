import type { TodoGroup, TodoItem, TodoSettings, TodoStatus } from "../gen";

export type Filter = "today" | "open" | "all";
export const FILTERS: readonly Filter[] = ["today", "open", "all"];

/** The task colour roles (`task.NAME` in a theme, `--y-task-NAME` in CSS). */
export const TASK_COLOURS = ["red", "orange", "yellow", "green", "teal", "blue", "purple", "gray"] as const;

/** CSS value for a status colour name (anything unknown is gray, like the core's validation). */
export function colourVar(name: string | null | undefined): string {
  return `var(--y-task-${name && (TASK_COLOURS as readonly string[]).includes(name) ? name : "gray"})`;
}

/** The statuses used when the core did not answer yet (the core's defaults). */
export const DEFAULT_SETTINGS: TodoSettings = {
  dir: "todos",
  defaultGroup: "inbox",
  showNoteTasks: false,
  statuses: [
    { name: "open", category: "open", color: "gray", key: "o" },
    { name: "in-progress", category: "active", color: "blue", key: "i" },
    { name: "done", category: "done", color: "green", key: "d" },
  ],
  warnings: [],
};

/** Stable identity of a row: the block id once there is one, else path and line. */
export const itemKey = (i: TodoItem): string => i.id ?? `${i.path}:${i.line}`;

export const isOpen = (i: TodoItem): boolean => i.category !== "done";

export function filterItems(items: readonly TodoItem[], f: Filter): TodoItem[] {
  switch (f) {
    case "today":
      return items.filter((i) => i.today && isOpen(i));
    case "open":
      return items.filter(isOpen);
    default:
      return [...items];
  }
}

export interface Section {
  id: string;
  title: string;
  /** Tasks of an ordinary note (read-only). */
  note: boolean;
  group: TodoGroup | null;
  items: TodoItem[];
}

const noteName = (p: string): string => p.replace(/\.md$/i, "");

/** Sections of the visible tasks: one per group (default group first), then one per note. Empty ones are left out. */
export function buildSections(items: readonly TodoItem[], groups: readonly TodoGroup[], settings: TodoSettings, f: Filter, groupId: string | null): Section[] {
  const visible = filterItems(items, f);
  const out: Section[] = [];
  const ordered = [...groups].sort((a, b) => Number(b.id === settings.defaultGroup) - Number(a.id === settings.defaultGroup));
  for (const g of ordered) {
    if (groupId && g.id !== groupId) continue;
    const its = visible.filter((i) => !i.noteTask && i.group === g.id);
    if (its.length) out.push({ id: g.id, title: g.name, note: false, group: g, items: its });
  }
  if (!groupId) {
    const byNote = new Map<string, TodoItem[]>();
    for (const i of visible) if (i.noteTask) byNote.set(i.path, [...(byNote.get(i.path) ?? []), i]);
    for (const [p, its] of byNote) out.push({ id: `note:${p}`, title: noteName(p), note: true, group: null, items: its });
  }
  return out;
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const WEEKDAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

function dayNumber(iso: string): number | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(iso);
  return m ? Math.round(Date.UTC(+m[1]!, +m[2]! - 1, +m[3]!) / 86_400_000) : null;
}

/** "today", "tomorrow", "yesterday", a weekday within the week, else "3 Dec" (with the year when it differs). */
export function dateLabel(date: string, today: string): string {
  const d = dayNumber(date);
  const t = dayNumber(today);
  if (d === null || t === null) return date;
  const diff = d - t;
  if (diff === 0) return "today";
  if (diff === 1) return "tomorrow";
  if (diff === -1) return "yesterday";
  const dt = new Date(d * 86_400_000);
  if (diff > 1 && diff < 7) return WEEKDAYS[dt.getUTCDay()]!;
  const base = `${dt.getUTCDate()} ${MONTHS[dt.getUTCMonth()]}`;
  return date.slice(0, 4) === today.slice(0, 4) ? base : `${base} ${dt.getUTCFullYear()}`;
}

/** "Mon 30 Nov 2026": the resolved date shown while typing in the schedule prompt. */
export function longDate(date: string): string {
  const d = dayNumber(date);
  if (d === null) return date;
  const dt = new Date(d * 86_400_000);
  return `${WEEKDAYS[dt.getUTCDay()]} ${dt.getUTCDate()} ${MONTHS[dt.getUTCMonth()]} ${dt.getUTCFullYear()}`;
}

const WEEKDAY_WORDS = /^(mon|tue|wed|thu|fri|sat|sun)(day|sday|nesday|rsday|urday)?$/;

/**
 * Whether a word has the shape of a date the core reads (today, tom, fri, +3d, 2026-12-03,
 * 12-03, 3.12.). Shape only: the core still decides, so `2-30` passes here and is flagged
 * "not a date" later; `!important` or `^caret` never get that far and stay text.
 */
export function looksLikeDate(word: string): boolean {
  const w = word.trim().toLowerCase();
  if (["today", "tod", "tomorrow", "tom"].includes(w)) return true;
  if (WEEKDAY_WORDS.test(w)) return true;
  if (/^\+\d{1,5}[dw]$/.test(w)) return true;
  const md = (m: string, d: string): boolean => +m >= 1 && +m <= 12 && +d >= 1 && +d <= 31;
  let m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(w);
  if (m) return md(m[2]!, m[3]!);
  m = /^(\d{1,2})-(\d{1,2})$/.exec(w);
  if (m) return md(m[1]!, m[2]!);
  m = /^(\d{1,2})\.(\d{1,2})\.$/.exec(w);
  return m ? md(m[2]!, m[1]!) : false;
}

export interface QuickAdd {
  text: string;
  group: TodoGroup | null;
  status: string | null;
  /** As typed (`today`, `+3d`); the core resolves it. */
  scheduled: string | null;
  due: string | null;
}

/**
 * Quick-add syntax: words starting with `@` (a group by id or name), `#` (a status),
 * `!` (scheduled date) or `^` (due date) are fields, the rest is the text. An `@` or `#`
 * word that names nothing known stays text ("mail @bob"), and so does a `!` or `^` word that
 * is not shaped like a date ("!important", "x^2").
 */
export function parseQuickAdd(input: string, groups: readonly TodoGroup[], statuses: readonly TodoStatus[]): QuickAdd {
  const r: QuickAdd = { text: "", group: null, status: null, scheduled: null, due: null };
  const keep: string[] = [];
  for (const w of input.split(/\s+/).filter(Boolean)) {
    const rest = w.slice(1);
    const lower = rest.toLowerCase();
    if (w[0] === "@" && rest) {
      const g = groups.find((x) => x.id === lower || x.name.toLowerCase() === lower || x.name.toLowerCase().replace(/\s+/g, "-") === lower);
      if (g) {
        r.group = g;
        continue;
      }
    } else if (w[0] === "#" && rest) {
      const s = statuses.find((x) => x.name === lower);
      if (s) {
        r.status = s.name;
        continue;
      }
    } else if (w[0] === "!" && rest && looksLikeDate(rest)) {
      r.scheduled = rest;
      continue;
    } else if (w[0] === "^" && rest && looksLikeDate(rest)) {
      r.due = rest;
      continue;
    }
    keep.push(w);
  }
  r.text = keep.join(" ");
  return r;
}

/** First status of a category (the one Space toggles to). */
export const firstOf = (s: TodoSettings, cat: TodoStatus["category"]): TodoStatus | undefined => s.statuses.find((x) => x.category === cat);

/** Where a duplicate error says the second copy is: `duplicate in <group>: the task (<id>) is in both groups`. */
export function parseDuplicate(message: string): { group: string; id: string } | null {
  const m = /duplicate in (.+?): the task \((t-[a-z0-9]+)\)/.exec(message);
  return m ? { group: m[1]!, id: m[2]! } : null;
}

export const errMessage = (e: unknown): string =>
  e instanceof Error ? e.message : typeof e === "object" && e && "message" in e ? String((e as { message: unknown }).message) : String(e);

export const errKind = (e: unknown): string | null => (typeof e === "object" && e && "kind" in e ? String((e as { kind: unknown }).kind) : null);
