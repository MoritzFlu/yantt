import type { DockviewGroupPanel, IDockviewPanel } from "dockview-core";
import { commands } from "../registry";
import { closePanel, getDockApi } from "./api";
import { toast } from "./toast";

type Dir = "left" | "right" | "top" | "bottom";

const isEditor = (p: { id: string }): boolean => p.id.startsWith("editor:");

function activeEditorPanel(): IDockviewPanel | undefined {
  const p = getDockApi()?.activePanel;
  return p && isEditor(p) ? p : undefined;
}

/** Nearest visible group holding editors in direction `dir` of `from`, by on-screen geometry. */
function neighbour(from: DockviewGroupPanel, dir: Dir): DockviewGroupPanel | undefined {
  const api = getDockApi();
  if (!api) return undefined;
  const r = from.element.getBoundingClientRect();
  const cx = (r.left + r.right) / 2;
  const cy = (r.top + r.bottom) / 2;
  let best: DockviewGroupPanel | undefined;
  let bestDist = Infinity;
  for (const g of api.groups) {
    if (g === from || !g.api.isVisible || !g.panels.some(isEditor)) continue;
    const b = g.element.getBoundingClientRect();
    const ok =
      (dir === "right" && b.left >= r.right - 1) ||
      (dir === "left" && b.right <= r.left + 1) ||
      (dir === "bottom" && b.top >= r.bottom - 1) ||
      (dir === "top" && b.bottom <= r.top + 1);
    if (!ok) continue;
    const d = Math.hypot((b.left + b.right) / 2 - cx, (b.top + b.bottom) / 2 - cy);
    if (d < bestDist) {
      bestDist = d;
      best = g;
    }
  }
  return best;
}

/** Splits the active editor off into a new group beside its own; false if it is alone in its group. */
export function splitActiveEditor(dir: Dir = "right"): boolean {
  const p = activeEditorPanel();
  if (!p || p.group.panels.length < 2) return false;
  p.api.moveTo({ group: p.group, position: dir });
  return true;
}

/** Moves the active editor into the neighbouring group in `dir`, or splits towards it if there is none. */
export function moveActiveEditor(dir: Dir): void {
  const p = activeEditorPanel();
  if (!p) return;
  const target = neighbour(p.group, dir);
  if (target) {
    p.api.moveTo({ group: target });
    p.api.setActive();
  } else if (!splitActiveEditor(dir)) toast("Nothing to move");
}

function focusGroup(step: 1 | -1): void {
  const api = getDockApi();
  if (!api) return;
  const groups = api.groups.filter((g) => g.api.isVisible && g.activePanel);
  if (groups.length === 0) return;
  const i = api.activeGroup ? groups.indexOf(api.activeGroup) : -1;
  const next = groups[(i + step + groups.length) % groups.length];
  next?.activePanel?.api.setActive();
}

/** Closes the active editor through the same path as its tab (the view flushes before closing). */
export function closeActiveEditor(): void {
  const p = activeEditorPanel();
  if (p) closePanel(p.id);
}

export function registerGroupCommands(): void {
  const reg = (id: string, title: string, run: () => void, keybinding?: string): void => {
    if (commands.has(id)) return;
    commands.register(id, { id, title, run, ...(keybinding ? { keybinding } : {}) });
  };
  reg("view.editor.split", "View: Split Editor Right", () => {
    if (!splitActiveEditor("right")) toast("Nothing to split");
  }, "Ctrl+\\");
  reg("view.editor.moveLeft", "View: Move Editor to Left Group", () => moveActiveEditor("left"));
  reg("view.editor.moveRight", "View: Move Editor to Right Group", () => moveActiveEditor("right"));
  reg("view.editor.moveAbove", "View: Move Editor to Above Group", () => moveActiveEditor("top"));
  reg("view.editor.moveBelow", "View: Move Editor to Below Group", () => moveActiveEditor("bottom"));
  reg("view.group.next", "View: Focus Next Group", () => focusGroup(1));
  reg("view.group.prev", "View: Focus Previous Group", () => focusGroup(-1));
  reg("view.editor.close", "View: Close Editor", closeActiveEditor, "Ctrl+W");
}
