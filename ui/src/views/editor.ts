import "../styles/editor.css";
import { dispatch, onCoreEvent } from "../ipc";
import { commands, statusItems, views, type View } from "../registry";
import type { SaveStatus, SaveTransport } from "../editor/autosave";
import { EditorController } from "../editor/controller";
import {
  activeEditor,
  allTracked,
  controllerForPath,
  installCoreEvents,
  lastFocusedPath,
  registerController,
  setActiveController,
  unregisterController,
} from "../editor/controllers";
import { closePanel, closePanelsWithPrefix, getDockApi, openInCenter, retitlePanel, setPanelTitle, tabElement } from "../shell/api";
import { frontmatterTitle } from "./context-header";
import { mutedMessage } from "../shell/dom";
import { refreshStatusBar } from "../shell/statusbar";
import { toastError } from "../shell/toast";
import { showModal } from "../shell/overlay";
import { openRequests } from "./explorer";
import { registerChangeFeatures } from "../editor/changes";
import { registerCitationCommands } from "../editor/preview/syntax/citations";
import { errorText } from "../util/error";
import { trackHideOnClose, type HideOnClose } from "../tray";

export const defaultTransport: SaveTransport = {
  async save(id, version, base, force, text) {
    const r = await dispatch({ type: "save", data: { id, version, base, force, text } });
    if (r.type === "saved") return { kind: "saved", version: r.data.version, hash: r.data.hash };
    if (r.type === "conflict") return { kind: "conflict", disk: r.data.disk, diskText: r.data.diskText, origin: r.data.origin };
    if (r.type === "missing") return { kind: "missing" };
    if (r.type === "saveQueued") return { kind: "queued", version: r.data.version };
    throw new Error(`unexpected reply: ${r.type}`);
  },
  async journal(id, base, text, version) {
    await dispatch({ type: "journal", data: { id, base, text, version } });
  },
  async discardRecovery(path) {
    await dispatch({ type: "discardRecovery", data: { path } });
  },
};

export { trackSaver } from "../editor/controllers";

/** Path of the note whose editor had focus most recently, if any. */
export function activeNotePath(): string | null {
  return lastFocusedPath();
}
let beforeUnloadInstalled = false;

const LABEL: Record<SaveStatus, string> = {
  clean: "Saved",
  dirty: "Edited",
  saving: "Saving…",
  queued: "Queued — git is running",
  conflict: "Conflict",
  error: "Save failed",
};

function errorKind(e: unknown): string | undefined {
  if (e && typeof e === "object" && "kind" in e) return String((e as { kind: unknown }).kind);
  return undefined;
}


function message(text: string): HTMLElement {
  const d = mutedMessage(text);
  d.classList.add("y-centered");
  return d;
}

const FLUSH_TIMEOUT_MS = 3000;

/** Flushes every open editor; resolves after at most 3 s even if a save hangs. */
export async function flushAll(timeoutMs: number = FLUSH_TIMEOUT_MS): Promise<void> {
  const all = Promise.allSettled(allTracked().map((t) => t.saver.flush()));
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<void>((r) => {
    timer = setTimeout(r, timeoutMs);
  });
  try {
    await Promise.race([all, timeout]);
  } finally {
    clearTimeout(timer);
  }
  // Whatever could not be saved goes to the journal right away.
  await Promise.allSettled(allTracked().filter((t) => t.saver.status !== "clean").map((t) => t.journalNow?.()));
}

let flushing: Promise<void> | null = null;

/**
 * `flushAll`, but a request that arrives while one runs (close button and a
 * SIGTERM at the same time) shares it instead of starting a second flush.
 */
export function flushOnce(): Promise<void> {
  flushing ??= flushAll().finally(() => {
    flushing = null;
  });
  return flushing;
}

/** Closes (disposes) all editor panels; each panel flushes before closing its document. */
export function closeAllEditors(): void {
  closePanelsWithPrefix("editor:");
}

/** Paths of open notes whose saver is not clean (call after `flushAll`). */
export function unsavedNotes(): string[] {
  return allTracked()
    .filter((t) => t.saver.status !== "clean")
    .map((t) => t.path);
}

export interface CloseDeps {
  flush(): Promise<void>;
  unsaved(): string[];
  destroy(): Promise<void> | void;
  /** Whether the close button hides the window to the tray (a tray icon is shown). */
  hideOnClose?(): boolean;
  /** Hides the window; rejects when that is not possible (then the window quits as without a tray). */
  hide?(): Promise<void> | void;
  /** Tells the user the window stays because notes could not be saved. */
  stayVisible?(paths: string[]): void;
}

/** What asked to close: the window's close button, or Quit (tray menu). Quit never hides. */
export type CloseReason = "button" | "quit";

/**
 * Builds a close-request handler that never drops unsaved edits without confirmation.
 * Every close flushes first. With a tray, the close button then hides the window; without
 * a tray, or when hiding fails, it quits as before. A Quit that arrives while a close is
 * in progress runs after it instead of being dropped.
 */
export function createCloseHandler(deps: CloseDeps): (reason?: CloseReason) => Promise<void> {
  let closing = false;
  let quitPending = false;
  /** The close is over; a Quit that came in meanwhile runs now unless the window is gone. */
  const finish = (destroyed: boolean): void => {
    closing = false;
    const quit = quitPending && !destroyed;
    quitPending = false;
    if (quit) void handle("quit");
  };
  const handle = async (reason: CloseReason = "button"): Promise<void> => {
    if (closing) {
      if (reason === "quit") quitPending = true;
      return;
    }
    closing = true;
    let paths: string[] = [];
    let failure: string | null = null;
    try {
      await deps.flush();
      paths = deps.unsaved();
    } catch {
      failure = "Saving failed";
    }
    if (reason === "button" && deps.hideOnClose?.() && deps.hide) {
      if (failure !== null || paths.length > 0) {
        // Notes that could not be saved: keep the window in front of the user.
        deps.stayVisible?.(paths);
        finish(false);
        return;
      }
      try {
        await deps.hide();
        finish(false);
        return;
      } catch (e) {
        console.warn("cannot hide the window; closing instead", e);
        // Fall through to the normal close.
      }
    }
    if (failure === null && paths.length === 0) {
      try {
        await deps.destroy();
      } finally {
        finish(true);
      }
      return;
    }
    const body = document.createElement("div");
    if (failure) {
      const p = document.createElement("p");
      p.textContent = failure;
      body.append(p);
    }
    if (paths.length) {
      const ul = document.createElement("ul");
      for (const path of paths) {
        const li = document.createElement("li");
        li.textContent = path;
        ul.append(li);
      }
      body.append(ul);
    }
    const q = document.createElement("p");
    q.textContent =
      "These notes could not be saved (conflict or error). Close anyway and lose these changes?";
    body.append(q);
    showModal({
      title: "Unsaved changes",
      body,
      actions: [
        {
          label: "Cancel",
          run: (close) => {
            close();
            // Cancel answers the pending Quit too.
            quitPending = false;
            finish(false);
          },
        },
        {
          label: "Close anyway",
          primary: true,
          run: async (close) => {
            close();
            try {
              await deps.destroy();
            } finally {
              finish(true);
            }
          },
        },
      ],
    });
  };
  return handle;
}

let unsubscribeSessionFlush: (() => void) | null = null;
let unsubscribeTray: (() => void) | null = null;

/** Intercepts window close so that pending edits are saved first (Tauri only). */
export async function installCloseFlush(tray: HideOnClose = trackHideOnClose()): Promise<void> {
  const { getCurrentWindow } = await import("@tauri-apps/api/window");
  const win = getCurrentWindow();
  const handler = createCloseHandler({
    flush: flushOnce,
    unsaved: unsavedNotes,
    destroy: () => win.destroy(),
    hideOnClose: tray.get,
    hide: () => win.hide(),
    stayVisible: (paths) =>
      toastError(
        paths.length ? `Not hidden: ${paths.join(", ")} could not be saved` : "Not hidden: saving failed",
      ),
  });
  // Quit from the tray menu.
  unsubscribeTray?.();
  const offQuit = onCoreEvent((e) => {
    if (e.type === "quitRequested") void handler("quit");
  });
  unsubscribeTray = () => {
    offQuit();
    tray.dispose();
  };
  // The session is ending (SIGTERM, SIGHUP): flush like the close button, then answer.
  unsubscribeSessionFlush?.();
  unsubscribeSessionFlush = onCoreEvent((e) => {
    if (e.type !== "flushRequested") return;
    const id = e.data.id;
    void flushOnce()
      .catch((err) => console.warn("flush at session end failed", err))
      .then(() => dispatch({ type: "flushDone", data: { id } }))
      .catch((err) => console.warn("flushDone failed", err));
  });
  await win.onCloseRequested((event) => {
    event.preventDefault();
    void handler("button");
  });
}

class EditorPanel implements View {
  readonly id = "editor";
  private root: HTMLElement | null = null;
  private ctl: EditorController | null = null;
  private docId: number | null = null;
  private disposed = false;
  private readonly panelId: string;

  constructor(
    private readonly path: string,
    private readonly transport: SaveTransport,
  ) {
    this.panelId = "editor:" + path;
  }

  mount(el: HTMLElement): void {
    const root = document.createElement("div");
    root.className = "y-editor-panel";
    el.appendChild(root);
    this.root = root;
    void this.load(root);
  }

  private async load(root: HTMLElement): Promise<void> {
    let reply;
    try {
      reply = await dispatch({ type: "open", data: { path: this.path } });
    } catch (e) {
      const kind = errorKind(e);
      if (kind === "notUtf8") root.appendChild(message("This file is not UTF-8 text and cannot be edited."));
      else if (kind === "notFound") root.appendChild(message("File not found."));
      else root.appendChild(message(`Could not open file: ${errorText(e)}`));
      return;
    }
    if (reply.type !== "opened") {
      root.appendChild(message("Could not open file."));
      return;
    }
    const { id, text, meta, hash, recovery, seenText, seenOrigin } = reply.data;
    this.docId = id;
    if (this.disposed) {
      void dispatch({ type: "close", data: { id } }).catch(() => {});
      return;
    }
    const ctl = new EditorController({
      root,
      path: this.path,
      docId: id,
      base: hash,
      text,
      meta,
      transport: this.transport,
      recovery,
      seenText,
      seenOrigin,
      panelId: this.panelId,
      onStatus: (s) => {
        refreshStatusBar();
        // The first edit makes a preview tab a normal one; a saved title change shows on the tab.
        if (s !== "clean") pinPreview(this.panelId);
        else this.syncTitle();
      },
      onError: (e) => toastError(`Save failed: ${errorText(e)}`, "Your edits are still in the editor and the recovery journal; fix the cause (disk space, permissions) and edit again to retry."),
      onFocus: (c) => {
        setActiveController(c);
        refreshStatusBar();
      },
      onMoved: (c) => retitlePanel(c.panelId, titleOf(c.path), { path: c.path }),
      onCloseRequest: (c) => closePanel(c.panelId),
    });
    this.ctl = ctl;
    this.syncTitle();
    registerController(ctl);
    setActiveController(ctl);
    refreshStatusBar();
    ctl.requestLint();
  }

  /** The tab shows the note's frontmatter title, else the file name (D110). */
  private syncTitle(): void {
    const c = this.ctl;
    if (!c) return;
    setPanelTitle(c.panelId, tabTitle(c.view.state.sliceDoc(0, Math.min(c.view.state.doc.length, 20000)), c.path));
  }

  dispose(): void {
    if (previewId === this.panelId) previewId = null;
    this.disposed = true;
    const { ctl, docId } = this;
    this.ctl = null;
    const done = async (): Promise<void> => {
      try {
        await ctl?.saver.flush();
      } catch {
        /* flush errors are reported via onError */
      }
      if (ctl) {
        unregisterController(ctl);
        ctl.dispose();
      }
      refreshStatusBar();
      if (docId !== null) await dispatch({ type: "close", data: { id: docId } }).catch(() => {});
    };
    void done();
    this.root?.remove();
    this.root = null;
  }

  state(): unknown {
    return { path: this.ctl?.path ?? this.path };
  }
}

function titleOf(path: string): string {
  return (path.split("/").pop() ?? path).replace(/\.md$/, "");
}

/** Tab title of a note: its frontmatter `title`, else the file name without `.md`. */
export function tabTitle(text: string, path: string): string {
  return frontmatterTitle(text) ?? titleOf(path);
}

/** The editor tab that a single click in the Explorer opened; the next such click replaces it (D109). */
let previewId: string | null = null;

/** Makes the preview tab (or `id` if it is the preview) a normal tab. */
export function pinPreview(id?: string): void {
  if (previewId === null || (id !== undefined && id !== previewId)) return;
  tabElement(previewId)?.classList.remove("y-tab-preview");
  previewId = null;
}

export function previewPanelId(): string | null {
  return previewId;
}

/**
 * Opens a note, activating an existing panel for it (even one whose dock id predates a rename).
 * `preview` (a single click in the Explorer) reuses the one preview tab; any other open of that
 * note, a double click or an edit keeps it.
 */
export function openNote(path: string, opts: { preview?: boolean } = {}): void {
  const id = controllerForPath(path)?.panelId ?? "editor:" + path;
  const exists = getDockApi()?.getPanel(id) !== undefined;
  if (exists) {
    if (!opts.preview) pinPreview(id);
    openInCenter(id, "editor", titleOf(path), { path });
    return;
  }
  const old = opts.preview ? previewId : null;
  openInCenter(id, "editor", titleOf(path), { path });
  if (!opts.preview) return;
  previewId = id;
  const tab = tabElement(id);
  tab?.classList.add("y-tab-preview");
  tab?.addEventListener("dblclick", () => pinPreview(id));
  if (old && old !== id) closePanel(old);
}

export function registerEditorView(transport: SaveTransport = defaultTransport): void {
  views.register("editor", (params) => new EditorPanel(String((params as { path?: string } | undefined)?.path ?? ""), transport));

  openRequests.addEventListener("open", (ev) => {
    const d = (ev as CustomEvent).detail as string | { path: string; preview?: boolean };
    if (typeof d === "string") openNote(d);
    else openNote(d.path, { preview: d.preview === true });
  });

  installCoreEvents();
  if (!commands.has("editor.clearMarks")) {
    commands.register("editor.clearMarks", {
      id: "editor.clearMarks",
      title: "Editor: Clear Change Marks",
      when: () => activeEditor() !== null,
      run: () => activeEditor()?.clearMarks(),
    });
  }

  registerChangeFeatures();
  registerCitationCommands();

  statusItems.register("save-status", {
    id: "save-status",
    side: "right",
    priority: 10,
    render(el) {
      const a = activeEditor();
      el.textContent = a ? LABEL[a.saver.status] : "";
    },
  });

  if (!beforeUnloadInstalled && typeof window !== "undefined") {
    beforeUnloadInstalled = true;
    window.addEventListener("beforeunload", () => {
      for (const t of allTracked()) void t.saver.flush();
    });
  }
}
