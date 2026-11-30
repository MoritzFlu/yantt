import type { TodoGroup, TodoItem, TodoSettings, TodoStatus } from "../gen";
import { errorText } from "../util/error";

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
  // Done tasks sit at the end of their section, in file order otherwise (ux3#21).
  const visible = [...filterItems(items, f).filter(isOpen), ...filterItems(items, f).filter((i) => !isOpen(i))];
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

/** A token of the capture line that names something that does not exist (or is unclear). */
export interface QuickAddProblem {
  /** The word as typed. */
  token: string;
  kind: "group" | "status";
  message: string;
  /** For an unknown group: the name `Ctrl+Enter` would create. */
  create?: string;
}

export interface QuickAdd {
  text: string;
  group: TodoGroup | null;
  status: string | null;
  /** As typed (`today`, `+3d`); the core resolves it and flags what it cannot read. */
  scheduled: string | null;
  due: string | null;
  /** Unknown or ambiguous `@group` / `status:` words; the line cannot be added until they are fixed. */
  problems: QuickAddProblem[];
  /** Deprecated spellings that were accepted (`#waiting`), with the one to use. */
  hints: string[];
}

/** The one element of `list` that `word` names: exact (id, name, slug of the name) first, else a unique prefix. */
function resolveBy<T>(list: readonly T[], word: string, names: (t: T) => string[]): { hit: T | null; ambiguous: T[] } {
  const w = word.toLowerCase();
  const exact = list.filter((t) => names(t).some((n) => n.toLowerCase() === w));
  if (exact.length === 1) return { hit: exact[0]!, ambiguous: [] };
  const pre = exact.length ? exact : list.filter((t) => names(t).some((n) => n.toLowerCase().startsWith(w)));
  return pre.length === 1 ? { hit: pre[0]!, ambiguous: [] } : { hit: null, ambiguous: pre };
}

const groupNames = (g: TodoGroup): string[] => [g.id, g.name, g.name.replace(/\s+/g, "-")];

/** Groups an `@word` could still become (autocomplete). */
export function groupMatches(groups: readonly TodoGroup[], word: string): TodoGroup[] {
  const w = word.toLowerCase();
  return groups.filter((g) => groupNames(g).some((n) => n.toLowerCase().startsWith(w)));
}

/** Statuses a `status:` word could still become (autocomplete). */
export function statusMatches(statuses: readonly TodoStatus[], word: string): TodoStatus[] {
  const w = word.toLowerCase();
  return statuses.filter((s) => s.name.toLowerCase().startsWith(w));
}

/**
 * The capture grammar (D102) for tasks: `@group` (id or name, a unique prefix is enough),
 * `status:x`, `!date` (scheduled) and `^date` (due); everything else is the text. A word that
 * names nothing known is never kept as text: it becomes a problem the caller shows and blocks
 * on (`@bob`, `status:later`). `#word` is the deprecated spelling of `status:word` (hint);
 * a hashtag with digits only and a backslash (`\@bob`, `\!wow`) keep the word as text.
 */
export function parseQuickAdd(input: string, groups: readonly TodoGroup[], statuses: readonly TodoStatus[]): QuickAdd {
  const r: QuickAdd = { text: "", group: null, status: null, scheduled: null, due: null, problems: [], hints: [] };
  const keep: string[] = [];
  const status = (w: string, word: string, deprecated: boolean): boolean => {
    const { hit, ambiguous } = resolveBy(statuses, word, (x) => [x.name]);
    if (hit) {
      r.status = hit.name;
      if (deprecated) r.hints.push(`${w} is the old spelling: use status:${hit.name}`);
      return true;
    }
    r.problems.push({ token: w, kind: "status", message: ambiguous.length ? `${w}: did you mean ${ambiguous.map((x) => x.name).join(" or ")}?` : `${w}: no such status (${statuses.map((x) => x.name).join(", ")})` });
    return true;
  };
  for (const w of input.split(/\s+/).filter(Boolean)) {
    const rest = w.slice(1);
    if (w[0] === "\\" && /^[@#!^]/.test(rest)) {
      keep.push(rest);
      continue;
    }
    if (w[0] === "@" && rest) {
      const { hit, ambiguous } = resolveBy(groups, rest, groupNames);
      if (hit) r.group = hit;
      else r.problems.push({ token: w, kind: "group", message: ambiguous.length ? `${w}: did you mean ${ambiguous.map((g) => g.name).join(" or ")}?` : `${w}: no such group`, ...(ambiguous.length ? {} : { create: rest }) });
      continue;
    }
    if (w[0] === "#" && rest && /^[\p{L}]/u.test(rest)) {
      // `#waiting` is the old spelling of `status:waiting`; any other hashtag is no task field.
      if (resolveBy(statuses, rest, (x) => [x.name]).hit) status(w, rest, true);
      else r.problems.push({ token: w, kind: "status", message: `${w}: tasks have statuses, not topics (status:x)` });
      continue;
    }
    const m = /^status:(.+)$/i.exec(w);
    if (m) {
      status(w, m[1]!, false);
      continue;
    }
    if (w[0] === "!" && rest) {
      r.scheduled = rest;
      continue;
    }
    if (w[0] === "^" && rest) {
      r.due = rest;
      continue;
    }
    keep.push(w);
  }
  r.text = keep.join(" ");
  return r;
}

/** The status a plain task has: the first open one (or the first done one). Active and other statuses get a chip. */
export const isDefaultStatus = (s: TodoSettings, i: TodoItem): boolean => i.category !== "active" && s.statuses.find((x) => x.category === i.category)?.name === i.status;

/** First status of a category (the one Space toggles to). */
export const firstOf = (s: TodoSettings, cat: TodoStatus["category"]): TodoStatus | undefined => s.statuses.find((x) => x.category === cat);

/** Where a duplicate error says the second copy is: `duplicate in <group>: the task (<id>) is in both groups`. */
export function parseDuplicate(message: string): { group: string; id: string } | null {
  const m = /duplicate in (.+?): the task \((t-[a-z0-9]+)\)/.exec(message);
  return m ? { group: m[1]!, id: m[2]! } : null;
}

export const errMessage = errorText;

export const errKind = (e: unknown): string | null => (typeof e === "object" && e && "kind" in e ? String((e as { kind: unknown }).kind) : null);
