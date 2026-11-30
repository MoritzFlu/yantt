import type { ChangeOrigin } from "../gen/ChangeOrigin";

/** An external text that "Keep mine" overwrote; the core also keeps it as a conflict copy (D92). */
export interface Overwritten {
  id: number;
  path: string;
  /** Who wrote the overwritten text (D38); null if unknown. */
  origin: ChangeOrigin | null;
  /** Unix ms of the overwrite. */
  at: number;
  /** The overwritten disk text. */
  text: string;
}

let nextId = 1;
let entries: Overwritten[] = [];
const listeners = new Set<() => void>();

const notify = (): void => {
  for (const f of [...listeners]) f();
};

export function overwrittenList(): readonly Overwritten[] {
  return entries;
}

export function recordOverwritten(e: Omit<Overwritten, "id" | "at">): void {
  entries = [{ ...e, id: nextId++, at: Date.now() }, ...entries];
  notify();
}

export function dismissOverwritten(id: number): void {
  entries = entries.filter((e) => e.id !== id);
  notify();
}

/** Test hook. */
export function clearOverwritten(): void {
  entries = [];
  notify();
}

export function onOverwrittenChange(f: () => void): () => void {
  listeners.add(f);
  return () => void listeners.delete(f);
}
