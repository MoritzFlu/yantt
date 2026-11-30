import type { EditorState } from "@codemirror/state";
import { activeEditor, allControllers, controllerForPath, onActiveEditorChange, onControllersChange } from "../editor/controllers";
import type { EditorController } from "../editor/controller";
import { frontmatterEnd } from "../editor/preview/parser/frontmatter";
import { icon } from "../shell/icons";
import "../styles/context.css";

/**
 * What the Context tabs (Outline, Backlinks, Tasks, Changes, Git) refer to (D99): by default the
 * active editor's note ("follow"); when pinned, one note that stays put while tabs are switched.
 */
let pinned: { id: number; path: string } | null = null;
const listeners = new Set<() => void>();

function emit(): void {
  for (const f of [...listeners]) f();
}

/** The pinned editor: its path follows renames; closing it ends the pin (back to following). */
function pinnedEditor(): EditorController | null {
  if (!pinned) return null;
  const c = allControllers().find((e) => e.docId === pinned!.id);
  if (!c) {
    pinned = null;
    return null;
  }
  pinned.path = c.path;
  return c;
}

/** The pinned note's path, or null while following the active editor. */
export function pinnedPath(): string | null {
  pinnedEditor();
  return pinned?.path ?? null;
}

/** Pins the open note `path` (null: follow the active editor again). A note that is not open cannot be pinned. */
export function setPinned(path: string | null): void {
  const c = path === null ? null : (controllerForPath(path) ?? null);
  const next = c ? { id: c.docId, path: c.path } : null;
  if (pinned?.id === next?.id) return;
  pinned = next;
  emit();
}

/** The editor the Context tabs refer to: the pinned note's, else the active one. */
export function contextController(): EditorController | null {
  return pinnedEditor() ?? (pinned ? null : activeEditor());
}

/** The note the Context tabs refer to: the pinned path, else the active editor's. */
export function contextPath(): string | null {
  return contextController()?.path ?? null;
}

/** Calls `f` when the target note, the pin or the open editors change; returns an unsubscribe. */
export function onContextChange(f: () => void): () => void {
  listeners.add(f);
  return () => void listeners.delete(f);
}

let wired = 0;
let wiredOffs: (() => void)[] = [];
function wire(): () => void {
  if (wired++ === 0) wiredOffs = [onActiveEditorChange(emit), onControllersChange(() => {
      pinnedEditor();
      emit();
    })];
  return () => {
    if (--wired === 0) {
      wiredOffs.forEach((f) => f());
      wiredOffs = [];
    }
  };
}

const stemOf = (path: string): string => path.slice(path.lastIndexOf("/") + 1).replace(/\.md$/i, "");

/** The frontmatter `title` of a note, or null. */
export function frontmatterTitle(text: string): string | null {
  const end = frontmatterEnd(text);
  if (end < 0) return null;
  const m = /^title:[ \t]*(.+?)[ \t]*$/m.exec(text.slice(0, end));
  const t = m ? m[1]!.replace(/^(["'])(.*)\1$/, "$2").trim() : "";
  return t || null;
}

/** Title of a note: frontmatter `title`, else the first H1, else the file name without `.md`. */
export function noteTitle(text: string, path: string): string {
  const end = frontmatterEnd(text);
  if (end >= 0) {
    const fm = text.slice(0, end);
    const m = /^title:[ \t]*(.+?)[ \t]*$/m.exec(fm);
    if (m) {
      const t = m[1]!.replace(/^(["'])(.*)\1$/, "$2").trim();
      if (t) return t;
    }
  }
  let inFence = false;
  for (const line of text.slice(end >= 0 ? end : 0).split("\n", 400)) {
    if (/^\s*(```|~~~)/.test(line)) inFence = !inFence;
    else if (!inFence) {
      const h = /^#[ \t]+(.+?)(?:[ \t]+#+)?[ \t]*$/.exec(line);
      if (h) return h[1]!.trim();
    }
  }
  return stemOf(path) || "Untitled";
}

/** Title of the note open in `state` (path may be unknown in tests). */
export function titleOfState(state: EditorState, path: string | undefined): string {
  return noteTitle(state.sliceDoc(0, Math.min(state.doc.length, 20000)), path ?? "");
}

let lastTitle = new Map<string, string>();

function describe(): { path: string; title: string } | null {
  const path = contextPath();
  if (path === null) return null;
  const c = contextController();
  const title = c ? titleOfState(c.view.state, c.path) : (lastTitle.get(path) ?? stemOf(path));
  lastTitle.set(path, title);
  return { path, title };
}

/** The header element of one Context tab; `dispose` unsubscribes. */
export interface ContextHeader {
  readonly el: HTMLElement;
  refresh(): void;
  dispose(): void;
}

export interface HeaderDeps {
  /** Reveals the note (opens or focuses its tab). */
  open(path: string): void;
}

const defaultDeps: HeaderDeps = {
  open(path) {
    void import("../editor/navigate").then((m) => m.openNoteAt(path));
  },
};

/** Builds the header that names the note the Context tabs refer to, with the follow/pin toggle. */
export function createContextHeader(deps: HeaderDeps = defaultDeps): ContextHeader {
  const el = document.createElement("div");
  el.className = "y-ctx-head";
  el.dataset.role = "context-header";
  const name = document.createElement("button");
  name.type = "button";
  name.className = "y-ctx-name";
  const title = document.createElement("span");
  title.className = "y-ctx-title";
  const where = document.createElement("span");
  where.className = "y-ctx-path y-muted";
  name.append(title, where);
  const pin = document.createElement("button");
  pin.type = "button";
  pin.className = "y-ctx-pin";
  el.append(name, pin);

  let shownPath: string | null = null;
  name.addEventListener("click", () => {
    if (shownPath) deps.open(shownPath);
  });
  pin.addEventListener("click", () => setPinned(pinnedPath() !== null ? null : contextPath()));

  function refresh(): void {
    const d = describe();
    shownPath = d?.path ?? null;
    const isPinned = pinnedPath() !== null;
    el.classList.toggle("y-pinned", isPinned);
    el.dataset.mode = isPinned ? "pinned" : "follow";
    name.disabled = d === null;
    title.textContent = d ? d.title : "No note open";
    where.textContent = d ? d.path : "";
    name.title = d ? `Show ${d.path}` : "";
    pin.innerHTML = icon(isPinned ? "pin" : "pinOff", 14);
    pin.setAttribute("aria-pressed", String(isPinned));
    const label = isPinned ? "Pinned to this note. Click to follow the active editor" : "Following the active editor. Click to pin this note";
    pin.title = label;
    pin.setAttribute("aria-label", label);
    pin.disabled = !isPinned && d === null;
  }

  const offWire = wire();
  const off = onContextChange(refresh);
  refresh();
  return {
    el,
    refresh,
    dispose() {
      off();
      offWire();
    },
  };
}

/** Prepends a header to a Context tab's container; returns it (call `dispose` with the view). */
export function mountContextHeader(host: HTMLElement): ContextHeader {
  const h = createContextHeader();
  host.prepend(h.el);
  return h;
}
