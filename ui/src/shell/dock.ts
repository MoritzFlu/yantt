import { createDockview } from "dockview-core/dist/dockview-core.js";
import type { DockviewApi, IContentRenderer, GroupPanelPartInitParameters } from "dockview-core";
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
import { setDockApi } from "./api";
import { registerGroupCommands } from "./editor-groups";
import { registerLayoutCommands } from "./layouts";

type Side = keyof StoredLayout["hidden"];
const PANEL_FOR: Record<Side, string> = { left: "explorer", right: "context", bottom: "terminal" };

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
  views.register("welcome", () => muted("Open a note from the Explorer", true));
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

export function defaultLayout(api: DockviewApi): void {
  api.addPanel({ id: "explorer", component: "explorer", title: "Explorer", initialWidth: 260 });
  api.addPanel({
    id: "welcome",
    component: "welcome",
    title: "Welcome",
    position: { referencePanel: "explorer", direction: "right" },
  });
  api.addPanel({
    id: "context",
    component: "outline",
    title: "Outline",
    initialWidth: 300,
    position: { direction: "right" },
  });
  api.addPanel({
    id: "backlinks",
    component: "backlinks",
    title: "Backlinks",
    position: { referencePanel: "context", direction: "within" },
  });
  api.getPanel("context")?.api.setActive();
  api.addPanel({
    id: "terminal",
    component: "placeholder",
    title: "Terminal",
    initialHeight: 240,
    position: { referencePanel: "welcome", direction: "below" },
  });
  api.getPanel("context")?.group.api.setVisible(false);
  api.getPanel("terminal")?.group.api.setVisible(false);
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
  });

  setDockApi(api);
  const group = (side: Side) => api.getPanel(PANEL_FOR[side])?.group;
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
          if (!group(s)) throw new Error(`missing panel ${PANEL_FOR[s]}`);
          group(s)?.api.setVisible(!stored.hidden[s]);
        }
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
      const g = group(side);
      if (!g) return;
      const visible = !g.api.isVisible;
      g.api.setVisible(visible);
      onToggle(side, visible);
      save();
    },
    reset() {
      try {
        deps.store?.removeItem(STORAGE_KEY);
      } catch {
        /* ignore */
      }
      api.clear();
      defaultLayout(api);
      for (const s of sides) onToggle(s, !isHidden(s));
      save();
    },
  };
}

export function registerShellCommands(dock: Dock): void {
  const soon = () => toast("Coming in a later milestone");
  commands.register("view.toggle.explorer", { id: "view.toggle.explorer", title: "View: Toggle Explorer", run: () => dock.toggle("left") });
  commands.register("view.toggle.sidebar", { id: "view.toggle.sidebar", title: "View: Toggle Sidebar", keybinding: "Ctrl+B", run: () => dock.toggle("left") });
  commands.register("view.toggle.panel", { id: "view.toggle.panel", title: "View: Toggle Panel", keybinding: "Ctrl+J", run: () => dock.toggle("bottom") });
  commands.register("view.toggle.context", { id: "view.toggle.context", title: "View: Toggle Context Bar", keybinding: "Ctrl+Alt+B", run: () => dock.toggle("right") });
  commands.register("view.toggle.search", { id: "view.toggle.search", title: "View: Toggle Search", run: soon });
  commands.register("view.toggle.git", { id: "view.toggle.git", title: "View: Toggle Git", run: soon });
  commands.register("layout.reset", { id: "layout.reset", title: "View: Reset Layout", run: () => dock.reset() });
  registerGroupCommands();
  registerLayoutCommands(dock);
}
