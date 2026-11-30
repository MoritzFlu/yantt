import type { FieldError, KeyBind, SettingDef, TodoStatus } from "../../gen";
import { normalise, normaliseCombo } from "../../shell/keys";
import type { Command } from "../../registry";

export type SectionId =
  | "general"
  | "editor"
  | "appearance"
  | "keybindings"
  | "tasks"
  | "git"
  | "zotero"
  | "lint"
  | "plots"
  | "commands"
  | "advanced";

export const SECTIONS: ReadonlyArray<{ id: SectionId; label: string }> = [
  { id: "general", label: "General" },
  { id: "editor", label: "Editor" },
  { id: "appearance", label: "Appearance" },
  { id: "keybindings", label: "Keybindings" },
  { id: "tasks", label: "Tasks" },
  { id: "git", label: "Git" },
  { id: "zotero", label: "Zotero" },
  { id: "lint", label: "Lint" },
  { id: "plots", label: "Plots / Export" },
  { id: "commands", label: "User commands" },
  { id: "advanced", label: "Advanced" },
];

/** The section a schema entry belongs to (its `section` label from the core). */
export function sectionOf(d: Pick<SettingDef, "section">): SectionId {
  const hit = SECTIONS.find((s) => s.label.toLowerCase() === d.section.toLowerCase());
  return hit ? hit.id : "advanced";
}

export const sectionLabel = (id: SectionId): string => SECTIONS.find((s) => s.id === id)?.label ?? id;

/** Settings that are not scalar schema entries but are found by the search. */
export const STATIC_ENTRIES: ReadonlyArray<{ section: SectionId; label: string; text: string }> = [
  { section: "keybindings", label: "Keyboard shortcuts", text: "keys shortcut binding rebind record conflict keymap.toml command" },
  { section: "tasks", label: "Task statuses", text: "status name category colour color key todo done open active reorder .notes.toml" },
  { section: "git", label: "Backup", text: "git backup repository commit identity user.name user.email push" },
  { section: "lint", label: "Lint rules and tools", text: "lint rule regex vale languagetool problems" },
  { section: "commands", label: "User commands", text: "command run shell palette [[commands]]" },
  { section: "appearance", label: "User CSS", text: "css user.css stylesheet theme dark light" },
  { section: "advanced", label: "Open config.toml / keymap.toml / .notes.toml as text", text: "advanced text file toml edit raw load warnings" },
];

export interface Hit {
  section: SectionId;
  label: string;
  /** Schema key when the hit is a setting. */
  key?: string;
}

/** Settings and sections matching every word of `query` (label first, then help text). */
export function searchSettings(query: string, schema: ReadonlyArray<SettingDef>): Hit[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return [];
  const scored: Array<{ hit: Hit; score: number }> = [];
  const consider = (hit: Hit, hay: string, label: string): void => {
    const h = hay.toLowerCase();
    if (!words.every((w) => h.includes(w))) return;
    const l = label.toLowerCase();
    scored.push({ hit, score: words.every((w) => l.includes(w)) ? (l.startsWith(words[0]!) ? 0 : 1) : 2 });
  };
  for (const d of schema) {
    const section = sectionOf(d);
    consider({ section, label: d.label, key: d.key }, `${d.label} ${d.description} ${d.key} ${sectionLabel(section)}`, d.label);
  }
  for (const e of STATIC_ENTRIES) consider({ section: e.section, label: e.label }, `${e.label} ${e.text} ${sectionLabel(e.section)}`, e.label);
  return scored.sort((a, b) => a.score - b.score).map((s) => s.hit);
}

// --- Key recording ----------------------------------------------------------

export type Recorded =
  | { kind: "ignore" }
  | { kind: "cancel" }
  | { kind: "invalid"; reason: string }
  | { kind: "combo"; combo: string };

const MODIFIER_KEYS = new Set(["Control", "Shift", "Alt", "Meta", "AltGraph"]);

/** Turns the keydown of a recording session into a key combination in the spelling of keymap.toml. */
export function recordKey(e: Pick<KeyboardEvent, "key" | "ctrlKey" | "altKey" | "shiftKey" | "metaKey">): Recorded {
  if (MODIFIER_KEYS.has(e.key)) return { kind: "ignore" };
  if (e.key === "Escape" && !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey) return { kind: "cancel" };
  if (e.metaKey) return { kind: "invalid", reason: "The Super/Meta key cannot be used" };
  const fKey = /^F([1-9]|1[0-2])$/.test(e.key);
  if (!e.ctrlKey && !e.altKey && !fKey) return { kind: "invalid", reason: "Hold Ctrl or Alt together with the key" };
  return { kind: "combo", combo: normalise(e as KeyboardEvent) };
}

/**
 * The command that already uses `combo` (or a chord starting with it), other than `command`.
 * `table` is the effective key table (`keyTable()`).
 */
export function findConflict(table: ReadonlyMap<string, string>, combo: string, command: string): string | null {
  const own = table.get(combo);
  if (own !== undefined && own !== command) return own;
  for (const [k, id] of table) if (id !== command && k.startsWith(`${combo} `)) return id;
  return null;
}

// --- keymap.toml bindings ---------------------------------------------------

const same = (a: string, b: string): boolean => normaliseCombo(a) === normaliseCombo(b);

/** `command` gets `combo`; its earlier binds and any user bind of `combo` are dropped (a default of another command is overridden by order). */
export function assignBinding(binds: ReadonlyArray<KeyBind>, command: string, combo: string): KeyBind[] {
  return [...binds.filter((b) => b.command !== command && !same(b.key, combo)), { key: combo, command }];
}

/** `command` is back to its default key. */
export function resetBinding(binds: ReadonlyArray<KeyBind>, command: string, defaultKey: string | null): KeyBind[] {
  return binds.filter((b) => b.command !== command && !(b.command === "" && defaultKey !== null && same(b.key, defaultKey)));
}

/** `command` has no key at all (its default is unbound explicitly). */
export function removeBinding(binds: ReadonlyArray<KeyBind>, command: string, defaultKey: string | null): KeyBind[] {
  const out = resetBinding(binds, command, defaultKey);
  if (defaultKey !== null) out.push({ key: defaultKey, command: "" });
  return out;
}

export interface KeyRow {
  id: string;
  title: string;
  /** The key in effect now. */
  key: string | null;
  defaultKey: string | null;
  source: "default" | "user" | "none";
  modified: boolean;
  global: boolean;
}

/** One row per command (sorted by title); `bindingFor` is the effective key of a command. */
export function keyRows(cmds: ReadonlyArray<Command>, bindingFor: (id: string) => string | undefined, binds: ReadonlyArray<KeyBind>): KeyRow[] {
  const rows = cmds.map((c): KeyRow => {
    const defaultKey = c.keybinding ? normaliseCombo(c.keybinding) : null;
    const key = bindingFor(c.id) ?? null;
    const modified =
      binds.some((b) => b.command === c.id) || (defaultKey !== null && binds.some((b) => b.command === "" && same(b.key, defaultKey)));
    return { id: c.id, title: c.title, key, defaultKey, source: modified ? "user" : key ? "default" : "none", modified, global: c.global === true };
  });
  return rows.sort((a, b) => a.title.localeCompare(b.title));
}

/** Rows whose title, id or key contain every word of `q`; `modifiedOnly` keeps changed rows. */
export function filterRows(rows: ReadonlyArray<KeyRow>, q: string, modifiedOnly: boolean): KeyRow[] {
  const words = q.toLowerCase().split(/\s+/).filter(Boolean);
  return rows.filter((r) => {
    if (modifiedOnly && !r.modified) return false;
    const hay = `${r.title} ${r.id} ${r.key ?? ""}`.toLowerCase();
    return words.every((w) => hay.includes(w));
  });
}

// --- Task statuses ----------------------------------------------------------

/** A new row: a free name, category open, grey, no key. */
export function addStatus(list: ReadonlyArray<TodoStatus>): TodoStatus[] {
  let n = list.length + 1;
  while (list.some((s) => s.name === `status-${n}`)) n++;
  return [...list, { name: `status-${n}`, category: "open", color: "gray", key: null }];
}

export function removeStatus(list: ReadonlyArray<TodoStatus>, i: number): TodoStatus[] {
  return list.filter((_, j) => j !== i);
}

export function moveStatus(list: ReadonlyArray<TodoStatus>, i: number, delta: -1 | 1): TodoStatus[] {
  const j = i + delta;
  if (j < 0 || j >= list.length) return [...list];
  const out = [...list];
  [out[i], out[j]] = [out[j]!, out[i]!];
  return out;
}

/** Messages of row `i` by field, from the core's `todo.status[i].<field>` keys. */
export function rowErrors(errors: ReadonlyArray<FieldError>, i: number): Partial<Record<"name" | "category" | "color" | "key", string>> {
  const out: Partial<Record<"name" | "category" | "color" | "key", string>> = {};
  const prefix = `todo.status[${i}].`;
  for (const e of errors) {
    if (!e.key.startsWith(prefix)) continue;
    out[e.key.slice(prefix.length) as "name"] = e.message;
  }
  return out;
}
