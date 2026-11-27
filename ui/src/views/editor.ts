import "../styles/editor.css";
import type { EditorView } from "@codemirror/view";
import { dispatch } from "../ipc";
import { statusItems, views, type View } from "../registry";
import { AutoSaver, type SaveStatus, type SaveTransport } from "../editor/autosave";
import { createEditor } from "../editor/editor-view";
import { closePanelsWithPrefix, openInCenter } from "../shell/api";
import { mutedMessage } from "../shell/dom";
import { refreshStatusBar } from "../shell/statusbar";
import { toast } from "../shell/toast";
import { showModal } from "../shell/overlay";
import { openRequests } from "./explorer";

const CONFLICT_MSG = "Changed on disk — autosave paused. Reload support comes in M1.";

export const defaultTransport: SaveTransport = {
  async save(id, version, base, force, text) {
    const r = await dispatch({ type: "save", data: { id, version, base, force, text } });
    if (r.type === "saved") return { kind: "saved", version: r.data.version, hash: r.data.hash };
    if (r.type === "conflict") return { kind: "conflict", disk: r.data.disk, diskText: r.data.diskText };
    if (r.type === "missing") return { kind: "missing" };
    throw new Error(`unexpected reply: ${r.type}`);
  },
};

const savers = new Map<AutoSaver, string>();
let lastFocusedPath: string | null = null;

/** Path of the note whose editor had focus most recently, if any. */
export function activeNotePath(): string | null {
  return lastFocusedPath;
}
let active: AutoSaver | null = null;
let beforeUnloadInstalled = false;

const LABEL: Record<SaveStatus, string> = {
  clean: "Saved",
  dirty: "Edited",
  saving: "Saving…",
  conflict: "Conflict",
  error: "Save failed",
};

function errorKind(e: unknown): string | undefined {
  if (e && typeof e === "object" && "kind" in e) return String((e as { kind: unknown }).kind);
  return undefined;
}

function errorText(e: unknown): string {
  if (e instanceof Error) return e.message;
  if (e && typeof e === "object" && "message" in e) return String((e as { message: unknown }).message);
  return String(e);
}

function message(text: string): HTMLElement {
  const d = mutedMessage(text);
  d.classList.add("y-centered");
  return d;
}

const FLUSH_TIMEOUT_MS = 3000;

/** Flushes every open editor; resolves after at most 3 s even if a save hangs. */
export async function flushAll(timeoutMs: number = FLUSH_TIMEOUT_MS): Promise<void> {
  const all = Promise.allSettled([...savers.keys()].map((s) => s.flush()));
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<void>((r) => {
    timer = setTimeout(r, timeoutMs);
  });
  try {
    await Promise.race([all, timeout]);
  } finally {
    clearTimeout(timer);
  }
}

/** Closes (disposes) all editor panels; each panel flushes before closing its document. */
export function closeAllEditors(): void {
  closePanelsWithPrefix("editor:");
}

/** Paths of open notes whose saver is not clean (call after `flushAll`). */
export function unsavedNotes(): string[] {
  return [...savers].filter(([s]) => s.status !== "clean").map(([, path]) => path);
}

/** Test hook: registers a saver for a path; returns an unregister function. */
export function trackSaver(saver: AutoSaver, path: string): () => void {
  savers.set(saver, path);
  return () => void savers.delete(saver);
}

export interface CloseDeps {
  flush(): Promise<void>;
  unsaved(): string[];
  destroy(): Promise<void> | void;
}

/** Builds a close-request handler that never drops unsaved edits without confirmation. */
export function createCloseHandler(deps: CloseDeps): () => Promise<void> {
  let closing = false;
  return async () => {
    if (closing) return;
    closing = true;
    let paths: string[] = [];
    let failure: string | null = null;
    try {
      await deps.flush();
      paths = deps.unsaved();
    } catch {
      failure = "Saving failed";
    }
    if (failure === null && paths.length === 0) {
      try {
        await deps.destroy();
      } finally {
        closing = false;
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
            closing = false;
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
              closing = false;
            }
          },
        },
      ],
    });
  };
}

/** Intercepts window close so that pending edits are saved first (Tauri only). */
export async function installCloseFlush(): Promise<void> {
  const { getCurrentWindow } = await import("@tauri-apps/api/window");
  const win = getCurrentWindow();
  const handler = createCloseHandler({
    flush: flushAll,
    unsaved: unsavedNotes,
    destroy: () => win.destroy(),
  });
  await win.onCloseRequested((event) => {
    event.preventDefault();
    void handler();
  });
}

class EditorPanel implements View {
  readonly id = "editor";
  private root: HTMLElement | null = null;
  private cm: EditorView | null = null;
  private saver: AutoSaver | null = null;
  private docId: number | null = null;
  private disposed = false;

  constructor(
    private readonly path: string,
    private readonly transport: SaveTransport,
  ) {}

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
    const { id, text, meta, hash } = reply.data;
    this.docId = id;
    if (this.disposed) {
      void dispatch({ type: "close", data: { id } }).catch(() => {});
      return;
    }
    const host = document.createElement("div");
    host.className = "y-editor-host";
    root.appendChild(host);

    const saver = new AutoSaver(id, this.transport, () => this.cm?.state.sliceDoc() ?? "", {
      base: hash,
      onStatus: () => refreshStatusBar(),
      onConflict: () => {
        toast(CONFLICT_MSG);
        const b = document.createElement("div");
        b.className = "y-banner";
        b.textContent = CONFLICT_MSG;
        root.prepend(b);
      },
      onError: (e) => toast(`Save failed: ${e instanceof Error ? e.message : String(e)}`),
    });
    this.saver = saver;
    savers.set(saver, this.path);
    active = saver;
    this.cm = createEditor(host, text, meta, () => saver.edited());
    this.cm.dom.addEventListener("focusin", () => {
      lastFocusedPath = this.path;
    });
    this.cm.dom.addEventListener("focusout", () => void saver.flush());
    this.cm.dom.addEventListener("focusin", () => {
      active = saver;
      refreshStatusBar();
    });
    refreshStatusBar();
  }

  dispose(): void {
    this.disposed = true;
    const { saver, docId, cm } = this;
    this.saver = null;
    const done = async (): Promise<void> => {
      try {
        await saver?.flush();
      } catch {
        /* flush errors are reported via onError */
      }
      saver?.dispose();
      if (saver) savers.delete(saver);
      if (active === saver) active = null;
      cm?.destroy();
      refreshStatusBar();
      if (docId !== null) await dispatch({ type: "close", data: { id: docId } }).catch(() => {});
    };
    void done();
    this.cm = null;
    this.root?.remove();
    this.root = null;
  }

  state(): unknown {
    return { path: this.path };
  }
}

export function registerEditorView(transport: SaveTransport = defaultTransport): void {
  views.register("editor", (params) => new EditorPanel(String((params as { path?: string } | undefined)?.path ?? ""), transport));

  openRequests.addEventListener("open", (ev) => {
    const path = String((ev as CustomEvent).detail);
    const title = (path.split("/").pop() ?? path).replace(/\.md$/, "");
    openInCenter("editor:" + path, "editor", title, { path });
  });

  statusItems.register("save-status", {
    id: "save-status",
    side: "right",
    priority: 10,
    render(el) {
      el.textContent = active ? LABEL[active.status] : "";
    },
  });

  if (!beforeUnloadInstalled && typeof window !== "undefined") {
    beforeUnloadInstalled = true;
    window.addEventListener("beforeunload", () => {
      for (const s of savers.keys()) void s.flush();
    });
  }
}
