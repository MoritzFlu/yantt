import { safeInsertPos } from "../editor/safe-insert";
import type { EditorView } from "@codemirror/view";
import type { DropItem } from "../gen/DropItem";
import { dispatch } from "../ipc";
import { activeEditor, allControllers } from "../editor/controllers";
import { showModal } from "../shell/overlay";
import { toast, toastError } from "../shell/toast";

/** Percent-encodes what would end a markdown link destination. */
function enc(path: string): string {
  return path.split("/").map((s) => encodeURIComponent(s).replace(/[()]/g, (c) => (c === "(" ? "%28" : "%29"))).join("/");
}

/** Link path from the directory `fromDir` of a note to the vault path `to`. */
export function relativePath(fromDir: string, to: string): string {
  const a = fromDir ? fromDir.split("/") : [];
  const b = to.split("/");
  let i = 0;
  while (i < a.length && i < b.length - 1 && a[i] === b[i]) i++;
  return [...Array<string>(a.length - i).fill(".."), ...b.slice(i)].join("/");
}

const stem = (name: string): string => name.replace(/\.[^.]*$/, "");

/** `[`, `]` and backslashes in link text would end or alter it. */
const text = (s: string): string => s.replace(/[\\[\]]/g, "\\$&");

/**
 * The markdown for the dropped files of a note in directory `noteDir`: images as `![name](path)`,
 * other files as links (a vault path relative to the note, an outside file as a `file://` URL).
 */
export function dropMarkdown(items: readonly DropItem[], noteDir: string): string {
  const out: string[] = [];
  for (const it of items) {
    if (it.kind === "image" && it.path) out.push(`![${text(stem(it.name))}](${enc(relativePath(noteDir, it.path))})`);
    else if (it.kind === "link") {
      const url = it.path ? enc(relativePath(noteDir, it.path)) : "file://" + enc(it.abs.replace(/\\/g, "/").replace(/^([^/])/, "/$1"));
      out.push(`[${text(it.name)}](${url})`);
    }
  }
  return out.join("\n\n");
}

const mib = (n: number): string => (n / (1024 * 1024)).toFixed(1) + " MB";

/** Asks whether the large images may be copied into the notes folder. */
export function confirmLarge(items: readonly DropItem[]): Promise<boolean> {
  return new Promise((resolve) => {
    const body = document.createElement("div");
    const p = document.createElement("p");
    p.textContent = "These images are larger than 20 MB. Copy them into the notes folder (assets/)?";
    const ul = document.createElement("ul");
    for (const it of items) {
      const li = document.createElement("li");
      li.textContent = `${it.name} (${mib(it.size)})`;
      ul.append(li);
    }
    body.append(p, ul);
    showModal({
      title: "Copy large images?",
      body,
      actions: [
        { label: "Cancel", run: (close) => (close(), resolve(false)) },
        { label: "Copy", primary: true, run: (close) => (close(), resolve(true)) },
      ],
    });
  });
}

/** The editor under the viewport point, else the active one. */
function targetAt(x: number, y: number): { view: EditorView; path: string } | null {
  const el = document.elementFromPoint?.(x, y);
  const dom = el?.closest(".cm-editor");
  if (dom) {
    const c = allControllers().find((t) => t.view.dom === dom);
    if (c) return { view: c.view, path: c.path };
  }
  const a = activeEditor();
  return a ? { view: a.view, path: a.path } : null;
}

/**
 * Handles files dropped on the window at viewport point (`x`, `y`): the core copies images
 * into `assets/` (not those already in the vault, and only after confirmation above 20 MB)
 * and only links other files; the markdown is inserted at the drop point.
 */
export async function handleDrop(paths: string[], x: number, y: number): Promise<void> {
  const target = targetAt(x, y);
  if (!target) {
    toast("Open a note first");
    return;
  }
  const { view, path } = target;
  try {
    const first = await dispatch({ type: "dropFiles", data: { note: path, paths, allowLarge: false } });
    if (first.type !== "dropped") return;
    let items = first.data.items;
    const big = items.filter((i) => i.kind === "confirm");
    if (big.length > 0 && (await confirmLarge(big))) {
      const again = await dispatch({ type: "dropFiles", data: { note: path, paths: big.map((i) => i.abs), allowLarge: true } });
      if (again.type === "dropped") {
        const byAbs = new Map(again.data.items.map((i) => [i.abs, i]));
        items = items.map((i) => (i.kind === "confirm" ? (byAbs.get(i.abs) ?? i) : i));
      }
    }
    for (const f of items.filter((i) => i.kind === "failed")) toastError(`Could not use ${f.name}: ${f.error ?? "unknown error"}`);
    const dir = path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : "";
    const md = dropMarkdown(items, dir);
    if (!md) return;
    const pos = safeInsertPos(view.state, view.posAtCoords({ x, y }) ?? view.state.selection.main.head);
    // A file dropped into the middle of a line goes onto lines of its own.
    const line = view.state.doc.lineAt(pos);
    const before = pos > line.from ? view.state.lineBreak + view.state.lineBreak : "";
    const after = pos < line.to ? view.state.lineBreak + view.state.lineBreak : "";
    const insert = (before + md + after).replace(/\n/g, view.state.lineBreak);
    view.dispatch({ changes: { from: pos, insert }, selection: { anchor: pos + insert.length }, userEvent: "input.drop" });
    view.focus();
  } catch (e) {
    toastError(`Could not drop the files: ${(e as { message?: string } | null)?.message ?? String(e)}`);
  }
}

type DragEvt = { type: "enter" | "over" | "drop" | "leave"; paths?: string[]; position?: { x: number; y: number } };

/** Subscribes to the webview's file drops (`onDragDropEvent`): `subscribe` gives the handler to Tauri. */
export function installDragDrop(subscribe: (h: (e: DragEvt) => void) => void): void {
  subscribe((e) => {
    document.body.classList.toggle("y-dropping", e.type === "enter" || e.type === "over");
    if (e.type !== "drop" || !e.paths || e.paths.length === 0) return;
    const r = window.devicePixelRatio || 1;
    void handleDrop(e.paths, (e.position?.x ?? 0) / r, (e.position?.y ?? 0) / r);
  });
}
