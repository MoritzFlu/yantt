import "../styles/explorer.css";
import type { DirEntry } from "../gen";
import { dispatch, onCoreEvent } from "../ipc";
import { commands, runCommand, views, type View } from "../registry";
import { mutedMessage } from "../shell/dom";
import { toast, toastError } from "../shell/toast";
import { listFacets, onNotesChange } from "../notes/cache";
import { changesStore, decorateChanged, type ChangesStore } from "../notes/changes";
import { anchorOf, isMenuKey, openContextMenu } from "../shell/contextmenu";
import { createNameField } from "../shell/namefield";
import { validateFolderName, validateNoteName } from "../shell/newnote";
import { badMove, deleteItem, defaultFileOps, moveInto, showFileMenu, type FileMenuHooks, type FileOps } from "./filemenu";
import { openNewNotePopover } from "../shell/newnote";
import { openFieldPopover } from "../shell/namefield";
import { decorateGit, renderRoots } from "../git/decorate";
import { gitStore, type GitStore } from "../git/store";
import { LENS_NAMES, LensPanel, errText, defaultLensDeps, type Lens, type LensDeps } from "./lenses";
import { errorText } from "../util/error";

export interface ExplorerDeps {
  list(dir: string | null): Promise<DirEntry[]>;
  open(path: string): void;
  /** A single click on a note: opens it in the preview tab (falls back to `open`). */
  openPreview?(path: string): void;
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

/** The tree row being dragged (shared: the drag data of a synthetic event may be unreadable). */
let drag: { path: string; isDir: boolean } | null = null;

export const defaultDeps: ExplorerDeps = {
  async list(dir) {
    const r = await dispatch({ type: "listDir", data: { dir } });
    if (r.type !== "dir") throw new Error(`unexpected reply: ${r.type}`);
    return r.data.entries;
  },
  open(path) {
    openRequests.dispatchEvent(new CustomEvent("open", { detail: path }));
  },
  openPreview(path) {
    openRequests.dispatchEvent(new CustomEvent("open", { detail: { path, preview: true } }));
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

const dir0 = (p: string): string | null => (p.includes("/") ? p.slice(0, p.lastIndexOf("/")) : null);

function sameEntries(a: DirEntry[], b: DirEntry[]): boolean {
  return a.length === b.length && a.every((x, i) => x.path === b[i]!.path && x.isDir === b[i]!.isDir);
}

export class ExplorerTree {
  private readonly tree: HTMLElement;
  private readonly cache = new Map<string, DirEntry[]>();
  private readonly expanded = new Set<string>();
  private rootEntries: DirEntry[] | null = null;
  private selected: HTMLElement | null = null;
  /** Set while a delete is in flight: where the selection goes once the row is gone. */
  private heir: { path: string; next: string | undefined; at: number; focused: boolean } | null = null;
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
      b.textContent = name === "Inbox" ? "Inbox (notes)" : name;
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
      if (row) void this.activate(row, true);
    });
    // A double click keeps the note: it leaves the preview tab.
    this.tree.addEventListener("dblclick", (e) => {
      const row = (e.target as HTMLElement).closest<HTMLElement>('[role="treeitem"]');
      if (row && !row.dataset.dir && row.dataset.path) this.deps.open(row.dataset.path);
    });
    this.tree.addEventListener("keydown", (e) => void this.onKey(e));
    this.tree.addEventListener("contextmenu", (e) => {
      const row = (e.target as HTMLElement).closest<HTMLElement>('[role="treeitem"]');
      if (!row) return;
      e.preventDefault();
      this.select(row);
      this.menu(row, { x: e.clientX, y: e.clientY });
    });
    this.tree.addEventListener("contextmenu", (e) => {
      if ((e.target as HTMLElement).closest('[role="treeitem"]')) return;
      e.preventDefault();
      this.rootMenu({ x: e.clientX, y: e.clientY });
    });
    this.installDnd();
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

  private hooks(row: HTMLElement | null): FileMenuHooks {
    return {
      rename: () => row && this.startRename(row),
      returnFocus: row,
      newFolder: (folder) => this.newFolder(folder, row ? anchorOf(row) : undefined),
      changed: (dirs, select) => void this.changed(dirs, select),
    };
  }

  private menu(row: HTMLElement, at: { x: number; y: number }): void {
    showFileMenu({ path: row.dataset.path!, isDir: !!row.dataset.dir }, at, this.hooks(row), this.ops());
  }

  /** Context menu of the empty tree area: actions for the vault root. */
  private rootMenu(at: { x: number; y: number }): void {
    openContextMenu(
      [
        { id: "newNote", label: "New Note Here", run: () => openNewNotePopover(null, at) },
        { id: "newFolder", label: "New Folder Here", run: () => this.newFolder(null, at) },
      ],
      at,
      { returnFocus: this.selected, label: "Folder actions" },
    );
  }

  /** Re-reads the listed folders, then selects `select` (a path) or the row that took the removed row's place. */
  private async changed(dirs: Array<string | null>, select?: string | null): Promise<void> {
    // Taken before anything is re-read: an external event may already have replaced the rows.
    const gone = this.heir;
    if (select !== null) this.heir = null;
    const focused = gone?.focused ?? this.tree.contains(document.activeElement);
    for (const d of new Set(dirs)) {
      if (d !== null) this.cache.delete(d);
      await this.refreshDir(d);
    }
    if (select) {
      await this.reveal(select);
      return;
    }
    if (select === null && gone) {
      this.heir = null;
      const now = this.visible();
      const next = now.find((r) => r.dataset.path === gone.path) ?? now.find((r) => r.dataset.path === gone.next) ?? now[Math.min(gone.at, now.length - 1)];
      if (next) this.select(next, focused);
    }
  }

  /** Expands the folders above `path`, re-reads the listing and selects its row without taking focus. */
  async reveal(path: string): Promise<void> {
    if (this.lens !== "Folders") return;
    const parts = path.split("/");
    let dir = "";
    for (let i = 0; i < parts.length - 1; i++) {
      dir = dir ? `${dir}/${parts[i]}` : parts[i]!;
      const row = this.visible().find((r) => r.dataset.path === dir && r.dataset.dir);
      if (!row) return;
      if (row.getAttribute("aria-expanded") !== "true") {
        this.cache.delete(dir);
        await this.expand(row);
      } else {
        this.cache.delete(dir);
        await this.refreshDir(dir);
      }
    }
    if (parts.length === 1) await this.refreshDir(null);
    const row = this.visible().find((r) => r.dataset.path === path);
    if (row) this.select(row, false);
  }

  private newFolder(folder: string | null, at?: { x: number; y: number }): void {
    openFieldPopover(
      {
        placeholder: folder ? `New folder in ${folder}` : "New folder name",
        submit: async (raw) => {
          const v = validateFolderName(raw);
          if (!v.ok) return v.error;
          const path = folder ? `${folder}/${v.name}` : v.name;
          try {
            await this.ops().mkdir(path);
          } catch (e) {
            const m = errText(e);
            return /exists/i.test(m) ? `${v.name} already exists here` : m;
          }
          await this.changed([folder], path);
          return null;
        },
      },
      at,
    );
  }

  selectedRow(): HTMLElement | null {
    return this.selected && this.selected.isConnected ? this.selected : null;
  }

  deleteSelected(row: HTMLElement): Promise<void> {
    return this.deleteRow(row);
  }

  newFolderHere(): void {
    this.newFolder(this.selectedFolder(), this.selected ? anchorOf(this.selected) : undefined);
  }

  private async deleteRow(row: HTMLElement): Promise<void> {
    // Remember who inherits the selection: the next row, else the previous one.
    const rows = this.visible();
    const at = rows.indexOf(row);
    this.heir = { path: row.dataset.path!, next: (rows[at + 1] ?? rows[at - 1])?.dataset.path, at: Math.max(0, at), focused: this.tree.contains(document.activeElement) };
    await deleteItem({ path: row.dataset.path!, isDir: !!row.dataset.dir }, this.ops(), this.hooks(row));
  }

  /** Moves the dragged item into `dest` (null: root). */
  private async dropInto(path: string, isDir: boolean, dest: string | null): Promise<void> {
    const t = { path, isDir };
    if (badMove(t, dest)) return;
    const parent = path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : null;
    try {
      const to = await moveInto(t, dest, this.ops());
      if (dest) this.expanded.add(dest);
      await this.changed([parent, dest], to);
    } catch (e) {
      const m = errText(e);
      toastError(`Could not move ${path.slice(path.lastIndexOf("/") + 1)}: ${/exists|conflict/i.test(m) ? "something of that name is already there" : m}`);
    }
  }

  private installDnd(): void {
    const clear = (): void => {
      for (const r of this.tree.querySelectorAll(".y-drop")) r.classList.remove("y-drop");
      this.tree.classList.remove("y-drop-root");
    };
    const target = (e: DragEvent): { dest: string | null; row: HTMLElement | null } => {
      const row = (e.target as HTMLElement).closest<HTMLElement>('[role="treeitem"]');
      if (!row) return { dest: null, row: null };
      const p = row.dataset.path!;
      if (row.dataset.dir) return { dest: p, row };
      return { dest: p.includes("/") ? p.slice(0, p.lastIndexOf("/")) : null, row: null };
    };
    this.tree.addEventListener("dragstart", (e) => {
      const row = (e.target as HTMLElement).closest<HTMLElement>('[role="treeitem"]');
      if (!row) return;
      drag = { path: row.dataset.path!, isDir: !!row.dataset.dir };
      e.dataTransfer?.setData("text/plain", drag.path);
      if (e.dataTransfer) e.dataTransfer.effectAllowed = "move";
    });
    this.tree.addEventListener("dragover", (e) => {
      if (!drag) return;
      const { dest, row } = target(e);
      clear();
      if (badMove(drag, dest)) return;
      e.preventDefault();
      if (row) row.classList.add("y-drop");
      else if (dest === null) this.tree.classList.add("y-drop-root");
      else this.tree.querySelector(`[role="treeitem"][data-path="${CSS.escape(dest)}"]`)?.classList.add("y-drop");
    });
    this.tree.addEventListener("dragleave", (e) => {
      if (e.target === this.tree) clear();
    });
    this.tree.addEventListener("dragend", () => {
      drag = null;
      clear();
    });
    this.tree.addEventListener("drop", (e) => {
      const d = drag;
      drag = null;
      clear();
      if (!d) return;
      e.preventDefault();
      void this.dropInto(d.path, d.isDir, target(e).dest);
    });
  }

  private lensMenu(row: HTMLElement, at: { x: number; y: number }): void {
    const path = row.dataset.path!;
    showFileMenu(
      { path, isDir: false },
      at,
      {
        returnFocus: row,
        changed: () => void this.lensPanel.refresh(true),
        rename: () => {
          const file = path.slice(path.lastIndexOf("/") + 1);
          openFieldPopover({ placeholder: "New name", initial: file.replace(/\.md$/i, ""), submit: (raw) => this.renameTo(path, raw) }, at);
        },
      },
      this.ops(),
    );
  }

  /** Renames the note at `path` to `raw` (same folder); returns an error message or null. */
  private async renameTo(path: string, raw: string, isDir = false): Promise<string | null> {
    if (isDir) return this.renameDir(path, raw);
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
    await this.changed([dir0(path)], to);
    return null;
  }

  /** Renames a folder in place (everything inside moves, links are fixed). */
  private async renameDir(path: string, raw: string): Promise<string | null> {
    const v = validateFolderName(raw);
    if (!v.ok) return v.error;
    const parent = path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : null;
    const to = parent ? `${parent}/${v.name}` : v.name;
    if (to === path) return null;
    try {
      await this.ops().moveDir(path, to);
    } catch (e) {
      const m = errText(e);
      return /exists|conflict/i.test(m) ? `${v.name} already exists here` : m;
    }
    if (this.expanded.delete(path)) this.expanded.add(to);
    for (const p of [...this.cache.keys()]) if (p === path || p.startsWith(`${path}/`)) this.cache.delete(p);
    for (const p of [...this.expanded]) if (p.startsWith(`${path}/`)) this.expanded.add(`${to}${p.slice(path.length)}`), this.expanded.delete(p);
    await this.changed([parent], to);
    return null;
  }

  startRename(row: HTMLElement): void {
    const nameEl = row.querySelector<HTMLElement>(".y-tree-name");
    if (!nameEl) return;
    const path = row.dataset.path!;
    const isDir = !!row.dataset.dir;
    const field = createNameField({
      placeholder: isDir ? "New folder name" : "New name",
      initial: nameEl.textContent ?? "",
      submit: (raw) => this.renameTo(path, raw, isDir),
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

  /** Reloads of the tree, one after another: two overlapping reloads (an in-app delete and the
   * watcher's event for it) would each clear the tree before their listing arrives and then both
   * render into it, showing every row twice. */
  private reloads: Promise<void> = Promise.resolve();

  private serial(task: () => Promise<void>): Promise<void> {
    const run = this.reloads.then(task, task);
    this.reloads = run.catch(() => {});
    return run;
  }

  async load(): Promise<void> {
    const path = this.selected?.dataset.path;
    const focused = this.tree.contains(document.activeElement);
    await this.serial(() => this.loadRaw());
    const row = path ? this.visible().find((r) => r.dataset.path === path) : undefined;
    if (row) this.select(row, focused);
  }

  private async loadRaw(): Promise<void> {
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
    // A re-render replaces the rows: the selection (and the focus in the tree) goes to the same path again.
    const path = this.selected?.dataset.path;
    const focused = this.tree.contains(document.activeElement);
    await this.serial(() => this.refreshDirRaw(dir));
    if (!path) return;
    const row = this.visible().find((r) => r.dataset.path === path);
    if (row && row !== this.selected) this.select(row, focused);
  }

  private async refreshDirRaw(dir: string | null): Promise<void> {
    if (dir === null) {
      const before = this.rootEntries;
      let entries: DirEntry[];
      try {
        entries = await this.deps.list(null);
      } catch {
        return;
      }
      if (before !== null && sameEntries(before, entries)) return;
      await this.loadRaw(); // already inside serial(): load() would wait for itself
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
      b.textContent = !f.indexing && f.inbox > 0 ? `Inbox (${f.inbox} note${f.inbox === 1 ? "" : "s"})` : "Inbox (notes)";
    } catch {
      b.textContent = "Inbox (notes)";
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
      toastError(`Could not read the folder: ${errorText(e)}`, "Refresh the Explorer to try again.");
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
      row.draggable = true;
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

  private async activate(row: HTMLElement, preview = false): Promise<void> {
    this.select(row);
    if (row.dataset.dir) {
      if (row.getAttribute("aria-expanded") === "true") this.collapse(row);
      else await this.expand(row);
    } else if (preview && this.deps.openPreview) this.deps.openPreview(row.dataset.path!);
    else this.deps.open(row.dataset.path!);
  }

  private select(row: HTMLElement, focus = true): void {
    if (this.selected) {
      this.selected.removeAttribute("aria-selected");
      this.selected.tabIndex = -1;
    }
    this.selected = row;
    row.setAttribute("aria-selected", "true");
    row.tabIndex = 0;
    if (focus) row.focus();
    else row.scrollIntoView?.({ block: "nearest" });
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
    if (cur && !e.ctrlKey && !e.altKey && !e.metaKey && (e.key === "F2" || e.key === "Delete")) {
      e.preventDefault();
      if (e.key === "F2") this.startRename(cur);
      else await this.deleteRow(cur);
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

/** Selects `path` in the Explorer tree (expanding its folders) without taking focus. */
export function revealInExplorer(path: string): void {
  void current?.reveal(path);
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
              runCommand("vault.open").catch((e) => toastError(`Could not open the folder: ${errorText(e)}`));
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
  const selRow = (): HTMLElement | null => current?.selectedRow() ?? null;
  const regRow = (id: string, title: string, run: (r: HTMLElement) => void | Promise<void>): void => {
    if (!commands.has(id)) commands.register(id, { id, title, when: () => selRow() !== null, run: () => void (selRow() && run(selRow()!)) });
  };
  regRow("explorer.rename", "Explorer: Rename", (r) => current?.startRename(r));
  regRow("explorer.delete", "Explorer: Delete", (r) => current?.deleteSelected(r));
  if (!commands.has("explorer.newFolder"))
    commands.register("explorer.newFolder", { id: "explorer.newFolder", title: "Explorer: New Folder", run: () => current?.newFolderHere() });
  if (!commands.has("explorer.refresh"))
    commands.register("explorer.refresh", {
      id: "explorer.refresh",
      title: "Explorer: Refresh",
      run: async () => {
        await current?.refresh();
        toast("Explorer refreshed");
      },
    });
}
