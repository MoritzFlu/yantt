import { dispatch } from "../ipc";
import { invalidateNotes } from "../notes/cache";
import { appState } from "../app-state";
import { allControllers } from "../editor/controllers";
import { closePanel } from "../shell/api";
import { openContextMenu, type MenuItem } from "../shell/contextmenu";
import { openNewNotePopover } from "../shell/newnote";
import { openQuickInput } from "../shell/quickinput";
import { toast, toastAction, toastError } from "../shell/toast";
import { existingFirst } from "../shell/pickers";
import { errText } from "./lenses";
import { gitStore } from "../git/store";

/** The side effects behind the file context menu (injectable for tests). */
export interface FileOps {
  showInFileManager(path: string): Promise<void>;
  move(from: string, to: string): Promise<void>;
  /** Vault-relative folders, sorted (not including the root). */
  listFolders(): Promise<string[]>;
  copy(text: string): Promise<void>;
  /** Absolute vault root, if known. */
  vaultRoot(): string | null;
  /** Creates a folder (and its parents); fails if it exists. */
  mkdir(path: string): Promise<void>;
  /** Renames or moves a folder with everything in it (links are fixed). */
  moveDir(from: string, to: string): Promise<void>;
  /** Moves a note or folder to the trash; resolves to the id `restore` needs. */
  trash(path: string): Promise<string>;
  /** Puts a trashed item back at `to`. */
  restore(trash: string, to: string): Promise<void>;
  /** Saves and closes the tabs of open notes at or below `path`; resolves to their paths (for `reopen`). */
  closeOpen?(path: string): Promise<string[]>;
  /** Opens notes again (after Undo of a delete). */
  reopen?(paths: string[]): void;
}

const MAX_FOLDERS = 2000;

export const defaultFileOps: FileOps = {
  async showInFileManager(path) {
    await dispatch({ type: "showInFileManager", data: { path } });
  },
  async move(from, to) {
    const r = await dispatch({ type: "move", data: { from, to, expect: null } });
    if (r.type !== "moved") throw new Error(`unexpected reply: ${r.type}`);
    invalidateNotes();
  },
  async listFolders() {
    const out: string[] = [];
    const queue: Array<string | null> = [null];
    while (queue.length > 0 && out.length < MAX_FOLDERS) {
      const dir = queue.shift()!;
      const r = await dispatch({ type: "listDir", data: { dir } });
      if (r.type !== "dir") break;
      for (const e of r.data.entries)
        if (e.isDir) {
          out.push(e.path);
          queue.push(e.path);
        }
    }
    return out.sort((a, b) => a.localeCompare(b));
  },
  async copy(text) {
    await navigator.clipboard.writeText(text);
  },
  vaultRoot: () => appState.vault,
  async mkdir(path) {
    await dispatch({ type: "mkdir", data: { path } });
  },
  async moveDir(from, to) {
    const r = await dispatch({ type: "moveDir", data: { from, to } });
    if (r.type !== "folderMoved") throw new Error(`unexpected reply: ${r.type}`);
    invalidateNotes();
    if (r.data.skipped.length) toastError(`${r.data.skipped.length} file(s) could not be moved`, r.data.skipped.slice(0, 3).join("; "));
  },
  async trash(path) {
    const r = await dispatch({ type: "trash", data: { path } });
    if (r.type !== "trashed") throw new Error(`unexpected reply: ${r.type}`);
    invalidateNotes();
    return r.data.trash;
  },
  async restore(trash, to) {
    await dispatch({ type: "restore", data: { trash, to } });
    invalidateNotes();
  },
  async closeOpen(path) {
    const mine = allControllers().filter((c) => c.path === path || c.path.startsWith(`${path}/`));
    const paths = mine.map((c) => c.path);
    for (const c of mine) {
      await c.saver.flush().catch(() => {});
      c.retire(); // the file is about to go: no "deleted outside the app" banner, no autosave
      closePanel(c.panelId);
    }
    return paths;
  },
  reopen(paths) {
    void import("./editor").then((m) => paths.forEach((p) => m.openNote(p)));
  },
};

export interface FileTarget {
  path: string;
  isDir: boolean;
}

export interface FileMenuHooks {
  /** Starts renaming in the view (inline field). */
  rename(): void;
  returnFocus?: HTMLElement | null;
  /** Starts a new folder in `folder` (null: the root); absent in the index lenses. */
  newFolder?(folder: string | null): void;
  /** A file operation changed these folders (null: the root); the view re-reads them. */
  changed?(dirs: Array<string | null>, select?: string | null): void;
}

const parentOf = (p: string): string | null => (p.includes("/") ? p.slice(0, p.lastIndexOf("/")) : null);
const isNote = (t: FileTarget): boolean => !t.isDir && t.path.toLowerCase().endsWith(".md");

/** The menu entries for one Explorer or lens row. */
export function buildFileMenu(t: FileTarget, hooks: FileMenuHooks, ops: FileOps = defaultFileOps, at: { x: number; y: number } = { x: 0, y: 0 }): MenuItem[] {
  const fail = (e: unknown): void => toastError(`Could not show it in the file manager: ${errText(e)}`);
  const root = ops.vaultRoot();
  const here = t.isDir ? t.path : parentOf(t.path);
  const items: MenuItem[] = [
    { id: "show", label: "Show in File Manager", run: () => void ops.showInFileManager(t.path).catch(fail) },
    { id: "newNote", label: "New Note Here", separatorBefore: true, run: () => openNewNotePopover(here, at) },
  ];
  if (hooks.newFolder) items.push({ id: "newFolder", label: "New Folder Here", run: () => hooks.newFolder!(here) });
  // The root folder of a nested repository: its mode, metadata and (plain ones) folders.
  if (t.isDir && t.path !== "" && gitStore().repos().some((r) => r.root === t.path)) {
    items.push({ id: "editRepo", label: "Edit Repository…", run: () => void import("../git/repodialog").then((m) => m.editRepositoryFlow(t.path)) });
  }
  if (t.isDir && gitStore().repos().some((r) => r.root === t.path && r.kind === "plain")) {
    items.push({ id: "folderSelection", label: "Edit Folder Selection…", run: () => void import("../git/repodialog").then((m) => m.editFoldersFlow(t.path)) });
  }
  items.push(
    { id: "rename", label: "Rename", disabled: !t.isDir && !isNote(t), run: () => hooks.rename() },
    { id: "move", label: "Move to…", disabled: !t.isDir && !isNote(t), run: () => void moveTo(t, ops, hooks) },
    { id: "delete", label: "Delete", disabled: !t.isDir && !isNote(t), run: () => void deleteItem(t, ops, hooks) },
    { id: "copyPath", label: "Copy Path", separatorBefore: true, run: () => void copy(ops, t.path, "Path copied") },
    {
      id: "copyAbs",
      label: "Copy Absolute Path",
      disabled: root === null,
      run: () => root !== null && void copy(ops, `${root.replace(/\/+$/, "")}/${t.path}`, "Absolute path copied"),
    },
  );
  return items;
}

async function copy(ops: FileOps, text: string, ok: string): Promise<void> {
  try {
    await ops.copy(text);
    toast(ok);
  } catch (e) {
    toastError(`Could not copy: ${errText(e)}`);
  }
}

/** Moves a note or folder to `destDir` (null: root) keeping its name; throws on failure. */
export async function moveInto(t: FileTarget, destDir: string | null, ops: FileOps): Promise<string> {
  const name = t.path.slice(t.path.lastIndexOf("/") + 1);
  const to = destDir ? `${destDir}/${name}` : name;
  if (t.isDir) await ops.moveDir(t.path, to);
  else await ops.move(t.path, to);
  return to;
}

/** Whether a folder move `t` -> `dest` is pointless or impossible (same place, into itself). */
export function badMove(t: FileTarget, dest: string | null): boolean {
  if (parentOf(t.path) === dest) return true;
  return t.isDir && dest !== null && (dest === t.path || dest.startsWith(`${t.path}/`));
}

async function moveTo(t: FileTarget, ops: FileOps, hooks: FileMenuHooks): Promise<void> {
  let folders: string[];
  try {
    folders = await ops.listFolders();
  } catch (e) {
    toastError(`Could not list the folders: ${errText(e)}`);
    return;
  }
  const file = t.path.slice(t.path.lastIndexOf("/") + 1);
  const here = parentOf(t.path);
  const known = ["", ...folders].filter((f) => !badMove(t, f === "" ? null : f));
  openQuickInput({
    placeholder: `Move ${file} to folder`,
    items: () => known.map((f) => ({ id: f, label: f === "" ? "/ (vault root)" : f, key: f === "" ? "/ root" : f })),
    // Typing a name: existing folders first (prefix, then contains); creating one is the last row.
    isSearch: (q) => q.trim() !== "",
    search: (q) => {
      const typed = q.trim().replace(/^\/+|\/+$/g, "");
      const rows = existingFirst(known.filter((f) => f !== ""), typed, "folder").map((i) => (i.detail ? { ...i, id: `\0new:${i.id}` } : i));
      return rows.filter((r) => !(r.id === `\0new:${typed}` && badMove(t, typed)));
    },
    onPick: (item) => {
      const dest = item.id.startsWith("\0new:") ? item.id.slice(5) : item.id;
      void moveInto(t, dest || null, ops).then(
        (to) => hooks.changed?.([here, dest || null], to),
        (e) => toastError(`Could not move ${file}: ${errText(e)}`, "Check that nothing of that name exists in the target folder."),
      );
    },
  });
}

/** Moves a note or folder to the trash with an Undo toast (D104). */
export async function deleteItem(t: FileTarget, ops: FileOps, hooks: FileMenuHooks): Promise<void> {
  const name = t.path.slice(t.path.lastIndexOf("/") + 1);
  const dir = parentOf(t.path);
  let id: string;
  // An open note leaves the editor first (a dirty one is saved, so the trash holds its latest text).
  const closed = (await ops.closeOpen?.(t.path)) ?? [];
  try {
    id = await ops.trash(t.path);
  } catch (e) {
    ops.reopen?.(closed);
    toastError(`Could not delete ${name}: ${errText(e)}`);
    return;
  }
  hooks.changed?.([dir], null);
  toastAction(
    `Deleted ${name}`,
    {
      label: "Undo",
      run: () =>
        void ops.restore(id, t.path).then(
          () => {
            hooks.changed?.([dir], t.path);
            ops.reopen?.(closed);
          },
          (e) => toastError(`Could not restore ${name}: ${errText(e)}`),
        ),
    },
    { ms: 8000 },
  );
}

/** Opens the file menu for a row at `at` (mouse position or row anchor). */
export function showFileMenu(t: FileTarget, at: { x: number; y: number }, hooks: FileMenuHooks, ops: FileOps = defaultFileOps): () => void {
  return openContextMenu(buildFileMenu(t, hooks, ops, at), at, { returnFocus: hooks.returnFocus ?? null, label: "File actions" });
}
