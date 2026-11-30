import type { BacklinkItem } from "../gen";
import { dispatch, onCoreEvent } from "../ipc";
import { commands, views, type View } from "../registry";
import { contextPath, mountContextHeader, onContextChange, type ContextHeader } from "./context-header";
import { openNoteAt, type At } from "../editor/navigate";
import { getDockApi } from "../shell/api";
import { errorText } from "../util/error";

export interface BacklinksReply {
  backlinks: BacklinkItem[];
  indexing: boolean;
}

export interface BacklinksDeps {
  fetch(path: string): Promise<BacklinksReply>;
  open(path: string, at?: At): void;
}

const defaultDeps: BacklinksDeps = {
  async fetch(path) {
    const r = await dispatch({ type: "backlinks", data: { path } });
    if (r.type !== "backlinks") throw new Error(`unexpected reply: ${r.type}`);
    return r.data;
  },
  open: openNoteAt,
};

/** Notes linking to the active note: path and line of each link; click opens it at that line. */
export class BacklinksView implements View {
  readonly id = "backlinks";
  private root: HTMLElement | null = null;
  private path: string | null = null;
  private seq = 0;
  private offs: (() => void)[] = [];
  private header: ContextHeader | null = null;

  constructor(private readonly deps: BacklinksDeps = defaultDeps) {}

  mount(el: HTMLElement): void {
    const root = document.createElement("div");
    root.className = "y-backlinks";
    root.setAttribute("role", "list");
    root.setAttribute("aria-label", "Backlinks");
    el.appendChild(root);
    this.header = mountContextHeader(el);
    this.root = root;
    this.offs.push(
      onContextChange(() => {
        const p = contextPath();
        if (p === this.path) return;
        this.path = p;
        void this.refresh();
      }),
      onCoreEvent((e) => {
        if (e.type === "indexChanged") {
          this.path = contextPath() ?? this.path;
          void this.refresh();
        }
      }),
    );
    this.path = contextPath();
    void this.refresh();
  }

  dispose(): void {
    this.seq++;
    for (const f of this.offs) f();
    this.offs = [];
    this.header?.dispose();
    this.header?.el.remove();
    this.header = null;
    this.root?.remove();
    this.root = null;
  }

  state(): unknown {
    return null;
  }

  private message(text: string): void {
    const m = document.createElement("div");
    m.className = "y-muted y-backlinks-empty";
    m.textContent = text;
    this.root?.replaceChildren(m);
  }

  async refresh(): Promise<void> {
    const seq = ++this.seq;
    const root = this.root;
    if (!root) return;
    const path = this.path;
    if (!path) {
      this.message("No note open");
      return;
    }
    let r: BacklinksReply;
    try {
      r = await this.deps.fetch(path);
    } catch (e) {
      if (seq === this.seq) this.message(errorText(e));
      return;
    }
    if (seq !== this.seq || !this.root) return;
    if (r.indexing) {
      this.message("indexing…");
      return;
    }
    if (r.backlinks.length === 0) {
      this.message("No backlinks");
      return;
    }
    root.replaceChildren(
      ...r.backlinks.map((b) => {
        const row = document.createElement("button");
        row.type = "button";
        row.className = "y-backlink";
        row.setAttribute("role", "listitem");
        row.dataset.path = b.path;
        row.dataset.line = String(b.line);
        const name = document.createElement("span");
        name.className = "y-backlink-path";
        name.textContent = b.path.replace(/\.md$/, "");
        const where = document.createElement("span");
        where.className = "y-backlink-line y-muted";
        where.textContent = `${b.wiki ? "[[link]]" : "link"} · line ${b.line}`;
        row.append(name, where);
        if (b.snippet) {
          const snip = document.createElement("span");
          snip.className = "y-backlink-snippet y-muted";
          snip.textContent = b.snippet;
          row.append(snip);
        }
        row.addEventListener("click", () => this.deps.open(b.path, { line: b.line }));
        return row;
      }),
    );
  }
}

export function registerBacklinksView(deps: BacklinksDeps = defaultDeps): void {
  if (!views.has("backlinks")) views.register("backlinks", () => new BacklinksView(deps));
  if (!commands.has("view.backlinks"))
    commands.register("view.backlinks", { id: "view.backlinks", title: "View: Show Backlinks", run: () => showBacklinks() });
}

/** Shows the Context bar with the Backlinks tab. */
export function showBacklinks(): void {
  const api = getDockApi();
  if (!api) return;
  let panel = api.getPanel("backlinks");
  if (!panel) {
    const ref = api.getPanel("context");
    panel = api.addPanel({
      id: "backlinks",
      component: "backlinks",
      title: "Backlinks",
      ...(ref ? { position: { referencePanel: "context", direction: "within" as const } } : { initialWidth: 300, position: { direction: "right" as const } }),
    });
  }
  panel.group.api.setVisible(true);
  panel.api.setActive();
}
