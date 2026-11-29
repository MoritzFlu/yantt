import { dispatch } from "../ipc";
import { invalidateNotes } from "../notes/cache";
import { appState } from "../app-state";
import { openContextMenu, type MenuItem } from "../shell/contextmenu";
import { openNewNotePopover } from "../shell/newnote";
import { openQuickInput } from "../shell/quickinput";
import { toast, toastError } from "../shell/toast";
import { errText } from "./lenses";

/** The side effects behind the file context menu (injectable for tests). */
export interface FileOps {
  showInFileManager(path: string): Promise<void>;
  move(from: string, to: string): Promise<void>;
  /** Vault-relative folders, sorted (not including the root). */
  listFolders(): Promise<string[]>;
  copy(text: string): Promise<void>;
  /** Absolute vault root, if known. */
  vaultRoot(): string | null;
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
};

export interface FileTarget {
  path: string;
  isDir: boolean;
}

export interface FileMenuHooks {
  /** Starts renaming in the view (inline field). */
  rename(): void;
  returnFocus?: HTMLElement | null;
}

const parentOf = (p: string): string | null => (p.includes("/") ? p.slice(0, p.lastIndexOf("/")) : null);
const isNote = (t: FileTarget): boolean => !t.isDir && t.path.toLowerCase().endsWith(".md");

/** The menu entries for one Explorer or lens row. */
export function buildFileMenu(t: FileTarget, hooks: FileMenuHooks, ops: FileOps = defaultFileOps, at: { x: number; y: number } = { x: 0, y: 0 }): MenuItem[] {
  const fail = (e: unknown): void => toastError(`Could not show it in the file manager: ${errText(e)}`);
  const root = ops.vaultRoot();
  return [
    { id: "show", label: "Show in File Manager", run: () => void ops.showInFileManager(t.path).catch(fail) },
    {
      id: "newNote",
      label: "New Note Here",
      separatorBefore: true,
      run: () => openNewNotePopover(t.isDir ? t.path : parentOf(t.path), at),
    },
    { id: "rename", label: "Rename", disabled: !isNote(t), run: () => hooks.rename() },
    { id: "move", label: "Move to…", disabled: !isNote(t), run: () => void moveTo(t, ops) },
    { id: "copyPath", label: "Copy Path", separatorBefore: true, run: () => void copy(ops, t.path, "Path copied") },
    {
      id: "copyAbs",
      label: "Copy Absolute Path",
      disabled: root === null,
      run: () => root !== null && void copy(ops, `${root.replace(/\/+$/, "")}/${t.path}`, "Absolute path copied"),
    },
  ];
}

async function copy(ops: FileOps, text: string, ok: string): Promise<void> {
  try {
    await ops.copy(text);
    toast(ok);
  } catch (e) {
    toastError(`Could not copy: ${errText(e)}`);
  }
}

async function moveTo(t: FileTarget, ops: FileOps): Promise<void> {
  let folders: string[];
  try {
    folders = await ops.listFolders();
  } catch (e) {
    toastError(`Could not list the folders: ${errText(e)}`);
    return;
  }
  const file = t.path.slice(t.path.lastIndexOf("/") + 1);
  const here = parentOf(t.path);
  openQuickInput({
    placeholder: `Move ${file} to folder`,
    items: () => ["", ...folders].filter((f) => f !== (here ?? "")).map((f) => ({ id: f, label: f === "" ? "/ (vault root)" : f, key: f === "" ? "/ root" : f })),
    onPick: (item) => {
      const to = item.id ? `${item.id}/${file}` : file;
      void ops.move(t.path, to).catch((e) => toastError(`Could not move ${file}: ${errText(e)}`, "Check that no note of that name exists in the target folder."));
    },
  });
}

/** Opens the file menu for a row at `at` (mouse position or row anchor). */
export function showFileMenu(t: FileTarget, at: { x: number; y: number }, hooks: FileMenuHooks, ops: FileOps = defaultFileOps): () => void {
  return openContextMenu(buildFileMenu(t, hooks, ops, at), at, { returnFocus: hooks.returnFocus ?? null, label: "File actions" });
}
