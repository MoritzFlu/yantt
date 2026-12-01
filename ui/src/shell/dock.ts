import { bindingFor } from "./keys";
import { activeEditor, onActiveEditorChange, watchDockActivation } from "../editor/controllers";
import { createDockview } from "dockview-core/dist/dockview-core.js";
import type { AddPanelOptions, DockviewApi, IContentRenderer, IDockviewPanel, GroupPanelPartInitParameters } from "dockview-core";
import { commands, views, type View } from "../registry";
import {
  STORAGE_KEY,
  browserStore,
  coreBackend,
  createLayoutSaver,
  loadCurrent,
  parseValue,
  type KeyValueStore,
  type LayoutBackend,
  type StoredLayout,
} from "./persist";
import { toast } from "./toast";
import { createNewNoteAction, createNewNoteField, runNewNote } from "./newnote";
import { setDockApi } from "./api";
import { registerGroupCommands } from "./editor-groups";
import { registerLayoutCommands } from "./layouts";
import { installTabMenu, registerTabCommands } from "./tabmenu";

type Side = keyof StoredLayout["hidden"];

/** Default widths of the side sheets; the editor gets the rest. */
export const SIDE_WIDTH = { left: 280, right: 300 } as const;
/** Side sheets never get narrower than this, nor wider than this share of the window. */
export const SIDE_MIN = 200;
/** The Context bar holds five tabs: below this width they would not fit. */
export const CONTEXT_MIN = 260;
export const SIDE_MAX_SHARE = 0.4;
/** An editor group never gets narrower than this (it is shrunk first in a small window). */
export const EDITOR_MIN = 360;

/** The width a side sheet should have in a window `total` px wide: its default, within [SIDE_MIN, share of total]. */
export function sideWidth(side: "left" | "right", total: number, current?: number): number {
  const max = Math.max(SIDE_MIN, Math.floor(total * SIDE_MAX_SHARE));
  const want = current !== undefined && current >= SIDE_MIN && current <= max ? current : SIDE_WIDTH[side];
  return Math.min(max, Math.max(SIDE_MIN, want));
}

/** The empty editor area names the three keys a new user needs (D109); labels follow the user's keymap. */
export function firstRunHints(): HTMLElement {
  const ul = document.createElement("ul");
  ul.className = "y-welcome-hints y-muted";
  const rows: [string, string][] = [
    ["workbench.quickOpen", "go to a note"],
    ["workbench.palette", "all commands"],
    ["tasks.add", "capture a task or note"],
    ["preferences.settings", "settings"],
  ];
  for (const [id, what] of rows) {
    const key = bindingFor(id);
    if (!key) continue;
    const li = document.createElement("li");
    const k = document.createElement("kbd");
    k.textContent = key;
    li.append(k, ` ${what}`);
    ul.append(li);
  }
  return ul;
}

function welcomeView(): View {
  let root: HTMLElement | null = null;
  return {
    id: "welcome",
    mount(el) {
      root = document.createElement("div");
      root.className = "y-welcome";
      const t = document.createElement("div");
      t.className = "y-muted";
      t.textContent = "Open a note from the Explorer, or create one";
      root.append(t, createNewNoteField().el, firstRunHints());
      el.appendChild(root);
    },
    dispose() {
      root?.remove();
    },
    state: () => null,
  };
}

function muted(text: string, centered: boolean): View {
  let root: HTMLElement | null = null;
  return {
    id: "text",
    mount(el) {
      root = document.createElement("div");
      root.className = centered ? "y-muted y-centered" : "y-muted";
      root.textContent = text;
      el.appendChild(root);
    },
    dispose() {
      root?.remove();
    },
    state: () => null,
  };
}

export function registerViews(): void {
  views.register("welcome", welcomeView);
  views.register("placeholder", (p) => muted(String((p as { title?: string } | undefined)?.title ?? ""), false));
}

function renderer(name: string): IContentRenderer {
  const element = document.createElement("div");
  element.className = "y-view";
  let view: View | undefined;
  return {
    element,
    init(p: GroupPanelPartInitParameters) {
      const factory = views.get(name);
      if (!factory) {
        element.textContent = `Unknown view: ${name}`;
        return;
      }
      view = factory({ ...(p.params ?? {}), title: p.title });
      view.mount(element, {});
    },
    dispose() {
      view?.dispose();
      view = undefined;
    },
  };
}

interface PanelSpec {
  component: string;
  title: string;
  side: Side;
  initialWidth?: number;
  initialHeight?: number;
  /** Share of the window height a bottom panel opens with (wins over `initialHeight`). */
  heightShare?: number;
}

/** The terminal opens with this share of the window height: tall enough for 80x24 and Claude Code. */
export const TERMINAL_HEIGHT_SHARE = 0.4;

/** Pixel height of a bottom panel that opens with `share` of the window (at least `floor`). */
export function bottomHeight(api: DockviewApi, share: number, floor = 160): number {
  return Math.max(floor, Math.round(api.height * share));
}

/** Tab tooltips of the Context bar: the labels are short so that all five tabs fit at 1280 px. */
const TAB_TIPS: Record<string, string> = {
  context: "Outline of the active note",
  backlinks: "Links: notes that link to the active note",
  tasks: "Tasks of the whole vault",
  changes: "Changes since you last looked",
  git: "Git status and sync",
};

/** Gives the side tabs their short titles (also for layouts saved with "Backlinks") and tooltips. */
export function tidySideTabs(api: DockviewApi): void {
  for (const [id, tip] of Object.entries(TAB_TIPS)) {
    const p = api.getPanel(id);
    if (!p) continue;
    const want = PANEL_SPECS[id]!.title;
    if (p.title !== want) p.api.setTitle(want);
    const tab = (p.view as unknown as { tab?: { element?: HTMLElement } }).tab?.element;
    if (tab) tab.title = tip;
  }
}

/** The dockable side panels: what `ensurePanel` re-creates after the user closed one. */
export const PANEL_SPECS: Record<string, PanelSpec> = {
  explorer: { component: "explorer", title: "Explorer", side: "left", initialWidth: SIDE_WIDTH.left },
  context: { component: "outline", title: "Outline", side: "right", initialWidth: SIDE_WIDTH.right },
  backlinks: { component: "backlinks", title: "Links", side: "right" },
  tasks: { component: "tasks", title: "Tasks", side: "right" },
  changes: { component: "changes", title: "Changes", side: "right" },
  git: { component: "git", title: "Git", side: "right" },
  terminal: { component: "terminal", title: "Terminal", side: "bottom", initialHeight: 240, heightShare: TERMINAL_HEIGHT_SHARE },
};

/** Panels of each side, main panel first. */
const SIDE_PANELS: Record<Side, string[]> = {
  left: ["explorer"],
  right: ["context", "backlinks", "tasks", "changes", "git"],
  bottom: ["terminal"],
};

/** The panel (any id) that anchors the editor area: the welcome panel or an editor. */
function editorAnchor(api: DockviewApi): string | undefined {
  return (api.getPanel("welcome") ?? api.panels.find((p) => p.id.startsWith("editor:")))?.id;
}

/** Position for re-adding `id` at its default place; falls back to the side's other panels. */
function defaultPosition(api: DockviewApi, id: string): AddPanelOptions["position"] {
  const spec = PANEL_SPECS[id]!;
  const sibling = SIDE_PANELS[spec.side].find((o) => o !== id && api.getPanel(o));
  if (sibling) return { referencePanel: sibling, direction: "within" };
  if (api.panels.length === 0) return undefined;
  switch (spec.side) {
    case "left":
      return { direction: "left" };
    case "right":
      return { direction: "right" };
    case "bottom":
      // Along the whole bottom edge (not under the editor column only), so a terminal gets the full width.
      return { direction: "below" };
  }
}

/** Adds the panel `id` at its default position unless it exists; returns it. */
export function ensurePanel(api: DockviewApi, id: string): IDockviewPanel | undefined {
  const spec = PANEL_SPECS[id];
  if (!spec) return undefined;
  const existing = api.getPanel(id);
  if (existing) return existing;
  const position = defaultPosition(api, id);
  return api.addPanel({
    id,
    component: spec.component,
    title: spec.title,
    ...(spec.initialWidth ? { initialWidth: spec.initialWidth } : {}),
    ...(spec.heightShare && api.height > 0 ? { initialHeight: bottomHeight(api, spec.heightShare) } : spec.initialHeight ? { initialHeight: spec.initialHeight } : {}),
    ...(position ? { position } : {}),
  });
}

/** Panels of the editor area: notes, the welcome tab, Settings and plain-text settings files. */
const isEditorish = (p: { id: string }): boolean => p.id.startsWith("editor:") || p.id === "welcome" || p.id === "settings" || p.id.startsWith("textfile:");

/**
 * Sane sizes for the default layout and after a hidden side sheet is shown: side sheets get their
 * default width (or keep a reasonable one), editor groups a minimum width, so the editor gets the
 * rest instead of being squeezed to a sliver.
 */
export function enforceSizes(api: DockviewApi, reset = false): void {
  const total = api.width;
  for (const g of api.groups) {
    const editor = g.panels.some(isEditorish);
    if (editor) {
      g.api.setConstraints({ minimumWidth: EDITOR_MIN });
      continue;
    }
    const first = g.panels[0]?.id;
    const side = first === "terminal" ? null : first === "explorer" ? "left" : "right";
    if (!side) continue;
    g.api.setConstraints({ minimumWidth: side === "right" ? CONTEXT_MIN : SIDE_MIN, maximumWidth: Math.max(SIDE_MIN, Math.floor(total * SIDE_MAX_SHARE)) });
    if (g.api.isVisible && total > 0) g.api.setSize({ width: sideWidth(side, total, reset ? undefined : g.api.width) });
  }
}

export function defaultLayout(api: DockviewApi): void {
  ensurePanel(api, "explorer");
  api.addPanel({
    id: "welcome",
    component: "welcome",
    title: "Welcome",
    position: { referencePanel: "explorer", direction: "right" },
  });
  ensurePanel(api, "context");
  ensurePanel(api, "backlinks");
  ensurePanel(api, "tasks");
  ensurePanel(api, "changes");
  ensurePanel(api, "git");
  api.getPanel("context")?.api.setActive();
  ensurePanel(api, "terminal");
  api.getPanel("context")?.group.api.setVisible(false);
  api.getPanel("terminal")?.group.api.setVisible(false);
  enforceSizes(api, true);
  tidySideTabs(api);
}

export interface Dock {
  api: DockviewApi;
  toggle(side: Side): void;
  isHidden(side: Side): boolean;
  reset(): void;
  /** Restores the saved layout (waits for the backend) and starts saving changes. */
  restore(): Promise<void>;
  /** The current layout as stored. */
  snapshot(): StoredLayout;
  /** Applies a stored layout; false (and the default layout) if it cannot be restored. */
  apply(layout: unknown): boolean;
}

export interface DockDeps {
  backend: LayoutBackend;
  store: KeyValueStore | null;
}

export function createDock(
  el: HTMLElement,
  onToggle: (side: Side, visible: boolean) => void = () => {},
  deps: DockDeps = { backend: coreBackend, store: browserStore() },
): Dock {
  el.classList.add("dockview-theme-yantt");
  const api = createDockview(el, {
    theme: { name: "yantt", className: "dockview-theme-yantt" },
    createComponent: (o) => renderer(o.name),
    createRightHeaderActionComponent: (group) => {
      const hasEditors = (): boolean => group.panels.some((p) => p.id.startsWith("editor:") || p.id === "welcome");
      const action = createNewNoteAction(hasEditors);
      let off: { dispose(): void } | undefined;
      return {
        element: action.element,
        init: (params) => {
          off = params.containerApi.onDidLayoutChange(() => action.refresh());
          action.refresh();
        },
        dispose: () => off?.dispose(),
      };
    },
  });

  setDockApi(api);
  installTabMenu(el, api);
  watchDockActivation(api);
  // The active editor group is marked only when there is more than one (see styles/context.css).
  // It follows the active editor, not the focused group (a click in the Context bar keeps it).
  const markSplits = (): void => {
    const n = api.groups.filter((g) => g.api.isVisible && g.panels.some(isEditorish)).length;
    el.classList.toggle("y-multi-editors", n > 1);
    const mine = activeEditor();
    const owner = mine ? api.getPanel(mine.panelId)?.group : undefined;
    for (const g of api.groups) g.element.classList.toggle("y-active-editor-group", g === owner);
  };
  api.onDidLayoutChange(markSplits);
  api.onDidActiveGroupChange(markSplits);
  api.onDidActivePanelChange(markSplits);
  onActiveEditorChange(markSplits);
  const group = (side: Side) => SIDE_PANELS[side].map((id) => api.getPanel(id)).find((p) => p)?.group;
  const isHidden = (side: Side): boolean => {
    const g = group(side);
    return g ? !g.api.isVisible : true;
  };
  const sides = ["left", "right", "bottom"] as const;
  const snapshot = (): StoredLayout => ({
    version: 1,
    dockview: api.toJSON(),
    hidden: { left: isHidden("left"), right: isHidden("right"), bottom: isHidden("bottom") },
  });
  api.onDidRemovePanel(() => {
    for (const s of sides) onToggle(s, !isHidden(s));
  });
  const saver = createLayoutSaver(deps.backend, deps.store);
  let active = false;
  const save = (): void => {
    if (active) saver.schedule(snapshot);
  };

  const apply = (stored: StoredLayout | null): boolean => {
    if (stored) {
      try {
        api.fromJSON(stored.dockview as never);
        for (const s of sides) {
          group(s)?.api.setVisible(!stored.hidden[s]);
        }
        enforceSizes(api);
        tidySideTabs(api);
        return true;
      } catch {
        /* fall through to the default layout */
      }
    }
    api.clear();
    defaultLayout(api);
    return false;
  };

  return {
    api,
    isHidden,
    apply(layout) {
      const ok = apply(parseValue(layout));
      for (const s of sides) onToggle(s, !isHidden(s));
      save();
      return ok;
    },
    snapshot,
    async restore() {
      const { stored, hadData } = await loadCurrent(deps.backend, deps.store);
      const ok = apply(stored);
      if (!ok && hadData) toast("Layout reset (saved layout could not be restored)");
      for (const s of sides) onToggle(s, !isHidden(s));
      api.onDidLayoutChange(save);
      active = true;
    },
    toggle(side) {
      let g = group(side);
      let visible: boolean;
      if (!g) {
        // The user closed every panel of this side: bring it back.
        for (const id of SIDE_PANELS[side]) ensurePanel(api, id);
        g = group(side);
        if (!g) return;
        api.getPanel(SIDE_PANELS[side][0]!)?.api.setActive();
        visible = true;
      } else visible = !g.api.isVisible;
      g.api.setVisible(visible);
      if (visible) enforceSizes(api);
      onToggle(side, visible);
      save();
    },
    reset() {
      try {
        deps.store?.removeItem(STORAGE_KEY);
      } catch {
        /* ignore */
      }
      resetLayout(api);
      for (const s of sides) onToggle(s, !isHidden(s));
      save();
    },
  };
}

/**
 * Puts the side sheets (Explorer, the Context bar) back at their default places and sizes. Open
 * notes, the Welcome tab, Settings and the terminal panel stay as they are: closing a panel
 * ends the programs running in it, and a note is not to be closed by a layout command. Without
 * any panel left there is nothing to keep, and the default layout is built.
 */
export function resetLayout(api: DockviewApi): void {
  const sideIds = Object.keys(PANEL_SPECS).filter((id) => id !== "terminal");
  for (const id of sideIds) api.getPanel(id)?.api.close();
  if (api.panels.length === 0) return defaultLayout(api);
  // Editor groups first: the Explorer anchors to the left edge, the Context bar to the right.
  for (const id of sideIds) ensurePanel(api, id);
  api.getPanel("context")?.api.setActive();
  api.getPanel("context")?.group.api.setVisible(false);
  api.getPanel("explorer")?.group.api.setVisible(true);
  enforceSizes(api, true);
  tidySideTabs(api);
}

export function registerShellCommands(dock: Dock): void {
  commands.register("view.toggle.explorer", { id: "view.toggle.explorer", title: "View: Toggle Explorer", run: () => dock.toggle("left") });
  commands.register("view.toggle.sidebar", { id: "view.toggle.sidebar", title: "View: Toggle Sidebar", keybinding: "Ctrl+B", run: () => dock.toggle("left") });
  commands.register("view.toggle.panel", { id: "view.toggle.panel", title: "View: Toggle Panel", keybinding: "Ctrl+J", run: () => dock.toggle("bottom") });
  commands.register("view.toggle.context", { id: "view.toggle.context", title: "View: Toggle Context Bar", keybinding: "Ctrl+Alt+B", run: () => dock.toggle("right") });
  commands.register("view.toggle.git", {
    id: "view.toggle.git",
    title: "View: Toggle Git",
    run: () => {
      const p = ensurePanel(dock.api, "git");
      if (!p) return;
      if (p.group.api.isVisible && p.group.activePanel?.id === "git") return dock.toggle("right");
      p.group.api.setVisible(true);
      p.api.setActive();
    },
  });
  commands.register("note.new", { id: "note.new", title: "Note: New Note…", keybinding: "Ctrl+N", run: runNewNote });
  commands.register("layout.reset", { id: "layout.reset", title: "View: Reset Layout", run: () => dock.reset() });
  registerGroupCommands();
  registerTabCommands();
  registerLayoutCommands(dock);
}
