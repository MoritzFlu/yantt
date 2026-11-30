import "../styles/changes.css";
import { mountContextHeader, type ContextHeader } from "./context-header";
import { commands, views, type View } from "../registry";
import { openNoteAt } from "../editor/navigate";
import { getDockApi } from "../shell/api";
import { ensurePanel } from "../shell/dock";
import { allControllers } from "../editor/controllers";
import { dismissOverwritten, type Overwritten } from "../editor/overwritten";
import { toast } from "../shell/toast";
import { changesStore, sourceWhen, type ChangeGroup, type ChangesStore } from "../notes/changes";

export interface ChangesDeps {
  store(): ChangesStore;
  open(path: string, at: { line: number }): void;
}

const defaultDeps: ChangesDeps = { store: changesStore, open: (p, at) => openNoteAt(p, at) };

const name = (path: string): string => path.replace(/\.md$/i, "");

/**
 * "Changes since you looked": one block per note with rows per hunk (source, time, first changed
 * line). Enter or a click jumps to the line; "Keep all" marks the note's changes as seen.
 */
export class ChangesView implements View {
  readonly id = "changes";
  private root: HTMLElement | null = null;
  private off: (() => void) | null = null;
  private store: ChangesStore | null = null;

  private header: ContextHeader | null = null;

  constructor(private readonly deps: ChangesDeps = defaultDeps) {}

  mount(el: HTMLElement): void {
    const root = document.createElement("div");
    root.className = "y-changes";
    root.setAttribute("role", "list");
    root.setAttribute("aria-label", "Changes since you looked");
    el.appendChild(root);
    this.header = mountContextHeader(el);
    this.root = root;
    root.addEventListener("keydown", (e) => this.onKey(e));
    this.store = this.deps.store();
    this.off = this.store.subscribe(() => this.render());
    this.render();
  }

  dispose(): void {
    this.header?.dispose();
    this.header?.el.remove();
    this.header = null;
    this.off?.();
    this.off = null;
    this.root?.remove();
    this.root = null;
  }

  state(): unknown {
    return null;
  }

  private buttons(): HTMLButtonElement[] {
    return [...(this.root?.querySelectorAll<HTMLButtonElement>("button") ?? [])];
  }

  private onKey(e: KeyboardEvent): void {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    const all = this.buttons();
    const i = all.indexOf(document.activeElement as HTMLButtonElement);
    const next = all[Math.max(0, Math.min(all.length - 1, i + (e.key === "ArrowDown" ? 1 : -1)))];
    if (!next) return;
    e.preventDefault();
    next.focus();
  }

  private render(): void {
    const root = this.root;
    if (!root || !this.store) return;
    const hadFocus = root.contains(document.activeElement);
    const groups = this.store.groups();
    const lost = this.store.overwritten();
    if (groups.length === 0 && lost.length === 0) {
      const m = document.createElement("div");
      m.className = "y-muted y-changes-empty";
      m.textContent = "Nothing changed since you looked. Edits by agents or other programs show up here.";
      root.replaceChildren(m);
      return;
    }
    root.replaceChildren(...lost.map((o) => this.overwrittenRow(o)), ...groups.map((g) => this.group(g)));
    if (hadFocus) this.buttons()[0]?.focus();
  }

  /** "claude-code's change was overwritten": Restore puts its text back; the core also kept a conflict copy. */
  private overwrittenRow(o: Overwritten): HTMLElement {
    const box = document.createElement("div");
    box.className = "y-chg-note y-chg-overwritten";
    box.setAttribute("role", "listitem");
    box.dataset.path = o.path;
    const head = document.createElement("div");
    head.className = "y-chg-head";
    const title = document.createElement("span");
    title.className = "y-chg-name";
    title.textContent = name(o.path);
    title.title = o.path;
    head.append(title);
    const msg = document.createElement("div");
    msg.className = "y-chg-line y-muted";
    msg.textContent = `${sourceWhen(o.origin ?? { kind: "external", op: null, client: null, at: 0 }, o.at)}: this change was overwritten by Keep mine. A copy is in the conflicts folder.`;
    const restore = document.createElement("button");
    restore.type = "button";
    restore.className = "y-chg-keep";
    restore.textContent = "Restore";
    restore.title = "Put this version back into the note (undoable)";
    restore.addEventListener("click", () => {
      const ctl = allControllers().find((c) => c.path === o.path);
      if (!ctl) {
        toast(`Open ${o.path} first, then restore.`);
        return;
      }
      ctl.restoreText(o.text);
      dismissOverwritten(o.id);
    });
    const dismiss = document.createElement("button");
    dismiss.type = "button";
    dismiss.className = "y-chg-keep";
    dismiss.textContent = "Dismiss";
    dismiss.addEventListener("click", () => dismissOverwritten(o.id));
    head.append(restore, dismiss);
    box.append(head, msg);
    return box;
  }

  private group(g: ChangeGroup): HTMLElement {
    const box = document.createElement("div");
    box.className = "y-chg-note";
    box.setAttribute("role", "listitem");
    box.dataset.path = g.path;
    const head = document.createElement("div");
    head.className = "y-chg-head";
    const title = document.createElement("span");
    title.className = "y-chg-name";
    title.textContent = name(g.path);
    title.title = g.path;
    const keep = document.createElement("button");
    keep.type = "button";
    keep.className = "y-chg-keep";
    keep.textContent = "Keep all";
    keep.title = `Mark the changes in ${g.path} as seen`;
    keep.addEventListener("click", () => void this.store?.keepAll(g.path));
    head.append(title, keep);
    box.append(head);
    for (const r of g.rows) {
      const b = document.createElement("button");
      b.type = "button";
      b.className = "y-chg-row";
      b.dataset.path = r.path;
      b.dataset.line = String(r.line);
      const src = document.createElement("span");
      src.className = "y-chg-src";
      src.textContent = sourceWhen(r.origin, r.at);
      const line = document.createElement("span");
      line.className = "y-chg-line y-muted";
      line.textContent = r.snippet ? `L${r.line} · ${r.snippet}` : `L${r.line}`;
      b.append(src, line);
      b.addEventListener("click", () => this.deps.open(r.path, { line: r.line }));
      box.append(b);
    }
    return box;
  }
}

/** Shows the Context bar with the Changes tab. */
export function showChanges(): void {
  const api = getDockApi();
  if (!api) return;
  const panel = ensurePanel(api, "changes");
  if (!panel) return;
  panel.group.api.setVisible(true);
  panel.api.setActive();
}

export function registerChangesView(deps: ChangesDeps = defaultDeps): void {
  if (!views.has("changes")) views.register("changes", () => new ChangesView(deps));
  if (!commands.has("view.changes"))
    commands.register("view.changes", { id: "view.changes", title: "View: Show Changes Since You Looked", run: () => showChanges() });
}
