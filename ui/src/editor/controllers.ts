import type { CoreEvent } from "../gen";
import { onCoreEvent } from "../ipc";
import type { AutoSaver } from "./autosave";
import type { EditorController } from "./controller";

/** Anything with a path and a saver that flush/close handling needs to know about. */
export interface Tracked {
  readonly path: string;
  readonly saver: AutoSaver;
  /** Writes the journal now if the document is dirty. */
  journalNow?(): Promise<void>;
}

const tracked = new Set<Tracked>();
const byId = new Map<number, EditorController>();
let activeController: EditorController | null = null;
let lastFocused: EditorController | null = null;
let unsubscribe: (() => void) | null = null;

const listListeners = new Set<() => void>();

/** Calls `f` whenever an editor controller is registered or unregistered; returns an unsubscribe. */
export function onControllersChange(f: () => void): () => void {
  listListeners.add(f);
  return () => void listListeners.delete(f);
}

function notifyList(): void {
  for (const f of [...listListeners]) f();
}

/** All open editor controllers. */
export function allControllers(): EditorController[] {
  return [...byId.values()];
}

export function registerController(c: EditorController): void {
  byId.set(c.docId, c);
  tracked.add(c);
  notifyList();
}

export function unregisterController(c: EditorController): void {
  if (byId.get(c.docId) === c) byId.delete(c.docId);
  tracked.delete(c);
  notifyList();
  if (activeController === c) {
    activeController = null;
    notifyActive();
  }
  if (lastFocused === c) lastFocused = null;
}

/** Test hook: tracks a bare saver; returns an untrack function. */
export function trackSaver(saver: AutoSaver, path: string): () => void {
  const t: Tracked = { path, saver };
  tracked.add(t);
  return () => void tracked.delete(t);
}

export function controllerFor(id: number): EditorController | undefined {
  return byId.get(id);
}

/** The editor controller currently showing `path` (follows docMoved renames). */
export function controllerForPath(path: string): EditorController | undefined {
  for (const c of byId.values()) if (c.path === path) return c;
  return undefined;
}

export function allTracked(): Tracked[] {
  return [...tracked];
}

const activeListeners = new Set<(c: EditorController | null) => void>();

function notifyActive(): void {
  for (const f of [...activeListeners]) f(activeController);
}

/** Calls `f` whenever the active editor changes (focus, open, close); returns an unsubscribe. */
export function onActiveEditorChange(f: (c: EditorController | null) => void): () => void {
  activeListeners.add(f);
  return () => void activeListeners.delete(f);
}

export function setActiveController(c: EditorController | null): void {
  const changed = activeController !== c;
  activeController = c;
  if (c) lastFocused = c;
  if (changed) notifyActive();
}

export function activeEditor(): EditorController | null {
  return activeController;
}

/** Path of the note whose editor had focus most recently, if any. */
export function lastFocusedPath(): string | null {
  return lastFocused?.path ?? null;
}

export function routeCoreEvent(e: CoreEvent): void {
  switch (e.type) {
    case "docChanged":
      controllerFor(e.data.id)?.onDocChanged(e.data.hash, e.data.text, e.data.origin);
      break;
    case "docMissing":
      controllerFor(e.data.id)?.onDocMissing();
      break;
    case "docMoved":
      controllerFor(e.data.id)?.onDocMoved(e.data.path);
      break;
    default:
      break;
  }
}

/** Subscribes the registry to core events (once). */
export function installCoreEvents(): void {
  if (!unsubscribe) unsubscribe = onCoreEvent(routeCoreEvent);
}
