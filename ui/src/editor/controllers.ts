import type { DockviewApi } from "dockview-core";
import { getDockApi } from "../shell/api";
import { touchRecent } from "../notes/recent";
import type { CoreEvent } from "../gen";
import { dispatch, onCoreEvent } from "../ipc";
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
  if (c) {
    lastFocused = c;
    touchRecent(c.path);
  }
  if (changed) notifyActive();
}

/**
 * The editor the commands, outline, backlinks and status bar act on: the one dockview last
 * activated (see `watchDockActivation`), or null if its tab is not showing in any group
 * (hidden behind another tab, or its group is collapsed): commands must not edit what the
 * user cannot see.
 */
export function activeEditor(): EditorController | null {
  const c = activeController;
  if (!c) return null;
  const panel = getDockApi()?.getPanel(c.panelId);
  if (panel && !(panel.group.activePanel === panel && panel.group.api.isVisible)) return null;
  return c;
}

/**
 * Derives the active editor from dockview (not from DOM focus): when the active panel or the
 * active group changes and the active panel is an editor, that editor becomes the active one.
 * Non-editor panels (Explorer, Context, terminal) keep the last editor. Returns an unsubscribe.
 */
export function watchDockActivation(api: DockviewApi): () => void {
  const sync = (): void => {
    const p = api.activePanel;
    if (!p) return;
    const c = allControllers().find((e) => e.panelId === p.id);
    if (c) setActiveController(c);
  };
  const subs = [api.onDidActivePanelChange(sync), api.onDidActiveGroupChange(sync)];
  return () => subs.forEach((d) => d.dispose());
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
    case "saveReplayed":
      void controllerFor(e.data.id)?.onSaveReplayed(e.data.version, e.data.outcome, e.data.hash);
      break;
    case "diagnostics":
      controllerFor(e.data.doc)?.onDiagnostics(e.data.version, e.data.items);
      break;
    case "gitFlushRequest":
      void flushUnder(e.data.root, e.data.id);
      break;
    default:
      break;
  }
}

const FLUSH_UNDER_MS = 3000;

/** Whether the note `path` lies in the repository `root` ("" and "." are the whole vault). */
export function underRoot(path: string, root: string): boolean {
  const r = root === "." ? "" : root.replace(/\/+$/, "");
  return r === "" || path === r || path.startsWith(r + "/");
}

/** Saves the dirty notes under `root` (at most 3 s), then tells the core it may go on (`gitFlushDone`). */
export async function flushUnder(root: string, id: number): Promise<void> {
  const mine = allTracked().filter((t) => underRoot(t.path, root));
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    await Promise.race([
      Promise.allSettled(mine.map((t) => t.saver.flush())),
      new Promise<void>((r) => {
        timer = setTimeout(r, FLUSH_UNDER_MS);
      }),
    ]);
    // Text that could not be saved is journaled, so the pull cannot lose it.
    await Promise.allSettled(mine.filter((t) => t.saver.status !== "clean").map((t) => t.journalNow?.()));
  } finally {
    clearTimeout(timer);
    await dispatch({ type: "gitFlushDone", data: { id } }).catch((e) => console.warn("gitFlushDone failed", e));
  }
}

/** Subscribes the registry to core events (once). */
export function installCoreEvents(): void {
  if (!unsubscribe) unsubscribe = onCoreEvent(routeCoreEvent);
}
