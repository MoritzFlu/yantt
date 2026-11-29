import "../styles/explorer.css";
import type { DirEntry } from "../gen";
import { dispatch, onCoreEvent } from "../ipc";
import { commands, runCommand, views, type View } from "../registry";
import { mutedMessage } from "../shell/dom";
import { toastError } from "../shell/toast";
import { listFacets, onNotesChange } from "../notes/cache";
import { changesStore, decorateChanged, type ChangesStore } from "../notes/changes";
import { anchorOf, isMenuKey, openContextMenu } from "../shell/contextmenu";
import { createNameField } from "../shell/namefield";
import { validateNoteName } from "../shell/newnote";
import { defaultFileOps, showFileMenu, type FileOps } from "./filemenu";
import { openFieldPopover } from "../shell/namefield";
import { decorateGit, renderRoots } from "../git/decorate";
import { gitStore, type GitStore } from "../git/store";
import { LENS_NAMES, LensPanel, errText, defaultLensDeps, type Lens, type LensDeps } from "./lenses";

export interface ExplorerDeps {
  list(dir: string | null): Promise<DirEntry[]>;
  open(path: string): void;
  /** Index data for the Topics / Types / Inbox / Recent lenses. */
  lens?: LensDeps;
  /** Side effects of the context menu (rename, move, file manager, clipboard). */
  ops?: FileOps;
  /** Changes since the user looked (rows of changed notes get a dot); the app-wide store by default. */
  changes?: () => ChangesStore;
  /** Git state for the repository badges and file dots; the app-wide store by default. */
  git?: () => GitStore;
  /** Opens the Git view (a click on a repository badge). */
  openGit?: () => void;
}

export const openRequests = new EventTarget();

export const defaultDeps: ExplorerDeps = {
  async list(dir) {
    const r = await dispatch({ type: "listDir", data: { dir } });
    if (r.type !== "dir") throw new Error(`unexpected reply: ${r.type}`);
    return r.data.entries;
  },
  open(path) {
    openRequests.dispatchEvent(new CustomEvent("open", { detail: path }));
  },
};

const CHEVRON =
  '<svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m9 18 6-6-6-6"/></svg>';

function msg(text: string, level: number): HTMLElement {
  const d = mutedMessage(text);
  d.classList.add("y-tree-msg");
  d.style.paddingLeft = `${level * 12 + 22}px`;
  return d;
}

function sameEntries(a: DirEntry[], b: DirEntry[]): boolean {
  return a.length === b.length && a.every((x, i) => x.path === b[i]!.path && x.isDir === b[i]!.isDir);
}

export class ExplorerTree {
  private readonly tree: HTMLElement;
  private readonly cache = new Map<string, DirEntry[]>();
  private readonly expanded = new Set<string>();
  private rootEntries: DirEntry[] | null = null;
  private selected: HTMLElement | null = null;
  private readonly strip: HTMLElement;
  private readonly lensPanel: LensPanel;
  private lens: Lens = "Folders";
  private offNotes: (() => void) | null = null;
  private offChanges: (() => void) | null = null;
  private offGit: (() => void) | null = null;
  private observer: MutationObserver | null = null;
  private resizer: ResizeObserver | null = null;

  constructor(
    private readonly root: HTMLElement,
    private readonly deps: ExplorerDeps,
  ) {
    const strip = document.createElement("div");
    strip.className = "y-lens-strip";
    this.strip = strip;
    LENS_NAMES.forEach((name, i) => {
      const b = document.createElement("button");
      b.className = "y-lens";
      b.textContent = name;
      b.dataset.lens = name;
      b.title = `${name} (Alt+${i + 1})`;
      if (name === "Folders") b.classList.add("active");
      b.addEventListener("click", () => void this.setLens(name));
      strip.appendChild(b);
    });
    // Lenses that do not fit the width move into this menu (Alt+1..5 and the palette still reach them).
    const more = document.createElement("button");
    more.className = "y-lens-more";
    more.textContent = "⋯";
    more.title = "More views";
    more.setAttribute("aria-haspopup", "menu");
    more.hidden = true;
    more.addEventListener("click", () => {
      const r = more.getBoundingClientRect();
      const items = [...strip.querySelectorAll<HTMLElement>(".y-lens[data-lens][hidden]")].map((b) => ({
        id: b.dataset.lens!,
        label: b.textContent ?? "",
        run: () => void this.setLens(b.dataset.lens as Lens),
      }));
      openContextMenu(items, { x: r.left, y: r.bottom }, { returnFocus: more, label: "Explorer views" });
    });
    strip.appendChild(more);
    if (typeof ResizeObserver === "function") {
      this.resizer = new ResizeObserver(() => this.fitStrip());
      this.resizer.observe(strip);
    }
    this.tree = document.createElement("div");
    this.tree.setAttribute("role", "tree");
    this.tree.className = "y-tree";
    const roots = document.createElement("div");
    roots.className = "y-git-roots";
    roots.setAttribute("aria-label", "Git repositories");
    root.append(strip, roots, this.tree);
    this.lensPanel = new LensPanel(root, deps.lens ?? defaultLensDeps, (p) => deps.open(p), (row, at) => this.lensMenu(row, at));
    this.offNotes = onNotesChange(() => {
      void this.updateInboxBadge();
      if (this.lens !== "Folders") void this.lensPanel.refresh();
    });
    void this.updateInboxBadge();
    const store = (deps.changes ?? changesStore)();
    const git = (deps.git ?? gitStore)();
    const openGit = deps.openGit ?? ((): void => void import("../git/commands").then((m) => m.showGit()));
    const decorate = (): void => {
      decorateChanged(root, store.byPath());
      decorateGit(root, git);
    };
    this.offChanges = store.subscribe(decorate);
    this.offGit = git.subscribe(() => {
      renderRoots(roots, git, openGit);
      decorate();
    });
    renderRoots(roots, git, openGit);
    // Rows are rebuilt on expand, refresh and lens switches: dot them again (attribute changes only, no loop).
    if (typeof MutationObserver === "function") {
      let queued = false;
      this.observer = new MutationObserver(() => {
        if (queued) return;
        queued = true;
        queueMicrotask(() => {
          queued = false;
          decorate();
        });
      });
      this.observer.observe(root, { childList: true, subtree: true });
    }
    decorate();
    this.tree.addEventListener("click", (e) => {
      const row = (e.target as HTMLElement).closest<HTMLElement>('[role="treeitem"]');
      if (row) void this.activate(row);
    });
    this.tree.addEventListener("keydown", (e) => void this.onKey(e));
    this.tree.addEventListener("contextmenu", (e) => {
      const row = (e.target as HTMLElement).closest<HTMLElement>('[role="treeitem"]');
      if (!row) return;
      e.preventDefault();
      this.select(row);
      this.menu(row, { x: e.clientX, y: e.clientY });
    });
  }

  /** The folder of the selected row (the row itself for a folder), or null for none / the root. */
  selectedFolder(): string | null {
    const row = this.selected;
    if (!row || !row.isConnected) return null;
    const p = row.dataset.path!;
    if (row.dataset.dir) return p;
    return p.includes("/") ? p.slice(0, p.lastIndexOf("/")) : null;
  }

  private ops(): FileOps {
    return this.deps.ops ?? defaultFileOps;
  }

  private menu(row: HTMLElement, at: { x: number; y: number }): void {
    showFileMenu({ path: row.dataset.path!, isDir: !!row.dataset.dir }, at, { rename: () => this.startRename(row), returnFocus: row }, this.ops());
  }

  private lensMenu(row: HTMLElement, at: { x: number; y: number }): void {
    const path = row.dataset.path!;
    showFileMenu(
      { path, isDir: false },
      at,
      {
        returnFocus: row,
        rename: () => {
          const file = path.slice(path.lastIndexOf("/") + 1);
          openFieldPopover({ placeholder: "New name", initial: file.replace(/\.md$/i, ""), submit: (raw) => this.renameTo(path, raw) }, at);
        },
      },
      this.ops(),
    );
  }

  /** Renames the note at `path` to `raw` (same folder); returns an error message or null. */
  private async renameTo(path: string, raw: string): Promise<string | null> {
    const v = validateNoteName(raw);
    if (!v.ok) return v.error;
    const dir = path.includes("/") ? path.slice(0, path.lastIndexOf("/") + 1) : "";
    const to = dir + v.name;
    if (to === path) return null;
    try {
      await this.ops().move(path, to);
    } catch (e) {
      const m = errText(e);
      return /exists|conflict/i.test(m) ? `${v.name} already exists here` : m;
    }
    void this.refresh();
    return null;
  }

  private startRename(row: HTMLElement): void {
    const nameEl = row.querySelector<HTMLElement>(".y-tree-name");
    if (!nameEl || row.dataset.dir) return;
    const path = row.dataset.path!;
    const field = createNameField({
      placeholder: "New name",
      initial: nameEl.textContent ?? "",
      submit: (raw) => this.renameTo(path, raw),
      onClose: () => {
        field.el.remove();
        nameEl.hidden = false;
        if (row.isConnected) row.focus();
      },
    });
    field.el.addEventListener("click", (e) => e.stopPropagation());
    nameEl.hidden = true;
    nameEl.after(field.el);
    field.focus();
    field.input.select();
  }

  async load(): Promise<void> {
    this.tree.replaceChildren();
    this.selected = null;
    const entries = await this.fetch(null);
    this.rootEntries = entries;
    if (entries === null) {
      this.tree.appendChild(msg("Could not read folder", 0));
      return;
    }
    if (entries.length === 0) {
      this.tree.appendChild(msg("No notes yet", 0));
      return;
    }
    await this.renderEntries(this.tree, entries, 1);
  }

  async refresh(): Promise<void> {
    this.cache.clear();
    await this.load();
  }

  /**
   * The listing of `dir` (null: root) changed on disk. Re-reads it if it is shown
   * and re-renders only when it differs; otherwise just forgets the cached listing.
   */
  async refreshDir(dir: string | null): Promise<void> {
    if (dir === null) {
      const before = this.rootEntries;
      let entries: DirEntry[];
      try {
        entries = await this.deps.list(null);
      } catch {
        return;
      }
      if (before !== null && sameEntries(before, entries)) return;
      await this.load();
      return;
    }
    const row = this.visible().find((r) => r.dataset.path === dir && r.dataset.dir);
    if (!row || row.getAttribute("aria-expanded") !== "true") {
      this.cache.delete(dir);
      return;
    }
    let entries: DirEntry[];
    try {
      entries = await this.deps.list(dir);
    } catch {
      return;
    }
    const before = this.cache.get(dir);
    if (before && sameEntries(before, entries)) return;
    this.cache.set(dir, entries);
    if (row.getAttribute("aria-expanded") !== "true") return;
    const g = this.groupOf(row);
    g.replaceChildren();
    const level = Number(row.getAttribute("aria-level"));
    if (entries.length === 0) g.appendChild(msg("Empty", level));
    else await this.renderEntries(g, entries, level + 1);
  }

  dispose(): void {
    this.offNotes?.();
    this.offNotes = null;
    this.offChanges?.();
    this.offChanges = null;
    this.offGit?.();
    this.offGit = null;
    this.observer?.disconnect();
    this.observer = null;
    this.resizer?.disconnect();
    this.resizer = null;
    this.root.replaceChildren();
  }

  get currentLens(): Lens {
    return this.lens;
  }

  /** Hides trailing lens buttons (never the active one) behind the "⋯" button until the strip fits. */
  fitStrip(): void {
    const btns = [...this.strip.querySelectorAll<HTMLButtonElement>(".y-lens[data-lens]")];
    const more = this.strip.querySelector<HTMLButtonElement>(".y-lens-more")!;
    for (const b of btns) b.hidden = false;
    more.hidden = true;
    if (this.strip.scrollWidth <= this.strip.clientWidth) return;
    more.hidden = false;
    for (let i = btns.length - 1; i >= 0 && this.strip.scrollWidth > this.strip.clientWidth; i--) {
      if (btns[i]!.dataset.lens !== this.lens) btns[i]!.hidden = true;
    }
  }

  /** Switches the Explorer lens (Folders is the file tree; the others come from the index). */
  async setLens(lens: Lens): Promise<void> {
    this.lens = lens;
    for (const b of this.strip.querySelectorAll<HTMLElement>(".y-lens")) b.classList.toggle("active", b.dataset.lens === lens);
    this.fitStrip();
    this.tree.hidden = lens !== "Folders";
    if (lens === "Folders") this.lensPanel.hide();
    else await this.lensPanel.show(lens);
  }

  private async updateInboxBadge(): Promise<void> {
    const b = this.strip.querySelector<HTMLElement>('[data-lens="Inbox"]');
    if (!b) return;
    try {
      const f = await (this.deps.lens?.facets ?? listFacets)();
      b.textContent = !f.indexing && f.inbox > 0 ? `Inbox (${f.inbox})` : "Inbox";
    } catch {
      b.textContent = "Inbox";
    }
    this.fitStrip();
  }

  private async fetch(dir: string | null): Promise<DirEntry[] | null> {
    if (dir !== null && this.cache.has(dir)) return this.cache.get(dir)!;
    try {
      const entries = await this.deps.list(dir);
      if (dir !== null) this.cache.set(dir, entries);
      return entries;
    } catch (e) {
      toastError(`Could not read the folder: ${e instanceof Error ? e.message : String(e)}`, "Refresh the Explorer to try again.");
      return null;
    }
  }

  private async renderEntries(parent: HTMLElement, entries: DirEntry[], level: number): Promise<void> {
    for (const en of entries) {
      const row = document.createElement("div");
      row.setAttribute("role", "treeitem");
      row.setAttribute("aria-level", String(level));
      row.tabIndex = -1;
      row.className = "y-tree-row";
      row.dataset.path = en.path;
      row.dataset.dir = en.isDir ? "1" : "";
      row.style.paddingLeft = `${(level - 1) * 12 + 4}px`;
      const chev = document.createElement("span");
      chev.className = "y-tree-chevron";
      if (en.isDir) chev.innerHTML = CHEVRON;
      const name = document.createElement("span");
      name.className = "y-tree-name";
      if (en.isDir) {
        row.setAttribute("aria-expanded", "false");
      } else if (en.name.endsWith(".md")) {
        name.textContent = en.name.slice(0, -3);
      } else {
        name.textContent = en.name;
        name.classList.add("y-tree-other");
      }
      if (en.isDir) name.textContent = en.name;
      row.append(chev, name);
      const group = document.createElement("div");
      group.setAttribute("role", "group");
      const wrap = document.createElement("div");
      wrap.className = "y-tree-node";
      wrap.append(row);
      if (en.isDir) wrap.append(group);
      parent.appendChild(wrap);
      if (en.isDir && this.expanded.has(en.path)) await this.expand(row);
    }
    if (!this.selected) this.tree.querySelector<HTMLElement>('[role="treeitem"]')?.setAttribute("tabindex", "0");
  }

  private groupOf(row: HTMLElement): HTMLElement {
    return row.nextElementSibling as HTMLElement;
  }

  private async expand(row: HTMLElement): Promise<void> {
    if (row.getAttribute("aria-expanded") === "true") return;
    const path = row.dataset.path!;
    const level = Number(row.getAttribute("aria-level"));
    row.setAttribute("aria-expanded", "true");
    this.expanded.add(path);
    const g = this.groupOf(row);
    g.replaceChildren();
    const entries = await this.fetch(path);
    if (entries === null) g.appendChild(msg("Could not read folder", level));
    else if (entries.length === 0) g.appendChild(msg("Empty", level));
    else await this.renderEntries(g, entries, level + 1);
  }

  private collapse(row: HTMLElement): void {
    row.setAttribute("aria-expanded", "false");
    this.expanded.delete(row.dataset.path!);
    this.groupOf(row).replaceChildren();
  }

  private async activate(row: HTMLElement): Promise<void> {
    this.select(row);
    if (row.dataset.dir) {
      if (row.getAttribute("aria-expanded") === "true") this.collapse(row);
      else await this.expand(row);
    } else this.deps.open(row.dataset.path!);
  }

  private select(row: HTMLElement): void {
    if (this.selected) {
      this.selected.removeAttribute("aria-selected");
      this.selected.tabIndex = -1;
    }
    this.selected = row;
    row.setAttribute("aria-selected", "true");
    row.tabIndex = 0;
    row.focus();
  }

  private visible(): HTMLElement[] {
    return [...this.tree.querySelectorAll<HTMLElement>('[role="treeitem"]')];
  }

  private async onKey(e: KeyboardEvent): Promise<void> {
    const rows = this.visible();
    if (rows.length === 0) return;
    const cur = this.selected && rows.includes(this.selected) ? this.selected : null;
    if (isMenuKey(e) && cur) {
      e.preventDefault();
      this.menu(cur, anchorOf(cur));
      return;
    }
    const i = cur ? rows.indexOf(cur) : -1;
    const go = (n: number) => {
      e.preventDefault();
      this.select(rows[Math.max(0, Math.min(rows.length - 1, n))]!);
    };
    switch (e.key) {
      case "ArrowDown":
        return go(i + 1);
      case "ArrowUp":
        return go(i < 0 ? 0 : i - 1);
      case "Home":
        return go(0);
      case "End":
        return go(rows.length - 1);
      case "Enter":
        if (cur) {
          e.preventDefault();
          await this.activate(cur);
        }
        return;
      case "ArrowRight":
        if (cur?.dataset.dir) {
          e.preventDefault();
          await this.expand(cur);
        }
        return;
      case "ArrowLeft":
        if (cur?.dataset.dir && cur.getAttribute("aria-expanded") === "true") {
          e.preventDefault();
          this.collapse(cur);
        }
        return;
    }
  }
}

let vaultReady = false;
const mounted = new Set<() => void>();

export function setExplorerVaultReady(ready: boolean): void {
  vaultReady = ready;
  for (const f of [...mounted]) f();
}

let current: ExplorerTree | null = null;

/** The Explorer's selected folder (see `ExplorerTree.selectedFolder`); null without a tree. */
export function explorerSelectedFolder(): string | null {
  return current?.selectedFolder() ?? null;
}

export function registerExplorerView(deps: ExplorerDeps = defaultDeps): void {
  views.register("explorer", () => {
    let root: HTMLElement | null = null;
    let update: (() => void) | null = null;
    let offEvents: (() => void) | null = null;
    return {
      id: "explorer",
      mount(el) {
        const host = document.createElement("div");
        host.className = "y-explorer";
        root = host;
        el.appendChild(host);
        let tree: ExplorerTree | null = null;
        update = () => {
          if (!vaultReady) {
            if (current === tree) current = null;
            tree = null;
            host.replaceChildren();
            const m = document.createElement("div");
            m.className = "y-muted y-explorer-empty";
            m.textContent = "No notes folder open";
            const b = document.createElement("button");
            b.className = "y-explorer-open";
            b.textContent = "Open folder…";
            b.addEventListener("click", () => {
              runCommand("vault.open").catch((e) => toastError(`Could not open the folder: ${e instanceof Error ? e.message : String(e)}`));
            });
            host.append(m, b);
          } else if (!tree) {
            host.replaceChildren();
            tree = new ExplorerTree(host, deps);
            current = tree;
            void tree.load();
          }
        };
        mounted.add(update);
        update();
        offEvents = onCoreEvent((e) => {
          if (e.type === "dirChanged") void tree?.refreshDir(e.data.dir);
        });
      },
      dispose() {
        offEvents?.();
        if (update) mounted.delete(update);
        root?.remove();
      },
      state: () => null,
    } satisfies View;
  });
  LENS_NAMES.forEach((name, i) => {
    const id = `explorer.lens.${name.toLowerCase()}`;
    if (!commands.has(id))
      commands.register(id, {
        id,
        title: `Explorer: Show ${name}`,
        keybinding: `Alt+${i + 1}`,
        run: async () => {
          await current?.setLens(name);
        },
      });
  });
  if (!commands.has("explorer.refresh"))
    commands.register("explorer.refresh", {
      id: "explorer.refresh",
      title: "Explorer: Refresh",
      run: async () => {
        await current?.refresh();
      },
    });
}
