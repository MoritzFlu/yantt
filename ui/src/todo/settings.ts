import type { TodoSettings } from "../gen";
import { DEFAULT_SETTINGS } from "./model";

let current: TodoSettings = DEFAULT_SETTINGS;
const subs = new Set<() => void>();

/** The statuses as last read from `.notes.toml` (the defaults before the first answer). */
export const todoSettings = (): TodoSettings => current;

export function setTodoSettings(s: TodoSettings): void {
  if (JSON.stringify(s) === JSON.stringify(current)) return;
  current = s;
  for (const f of [...subs]) f();
}

/** Calls `f` when the statuses changed; returns an unsubscribe. */
export function onTodoSettings(f: () => void): () => void {
  subs.add(f);
  return () => void subs.delete(f);
}

/** Colour name of the status called `name`, or null when there is no such status. */
export function statusColourName(name: string): string | null {
  return current.statuses.find((s) => s.name === name)?.color ?? null;
}
