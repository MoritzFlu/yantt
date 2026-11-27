import { createDockview } from "dockview-core/dist/dockview-core.js";
import type { DockviewApi, IContentRenderer, GroupPanelPartInitParameters } from "dockview-core";
import { commands, views, type View } from "../registry";
import { parse, serialise, type StoredLayout } from "./persist";
import { toast } from "./toast";
import { registerExplorerView } from "../views/explorer";
import { registerEditorView } from "../views/editor";

export const STORAGE_KEY = "yantt.layout.v1";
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
  views.register("welcome", () => muted("Open a note from the Explorer (Ctrl+P)", true));
  views.register("placeholder", (p) => muted(String((p as { title?: string } | undefined)?.title ?? ""), false));
  registerExplorerView();
  registerEditorView();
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
    component: "placeholder",
    title: "Note",
    initialWidth: 300,
    position: { direction: "right" },
  });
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

let dockApi: DockviewApi | undefined;

/** Opens (or focuses) a panel in the centre group; closes the welcome panel if it is alone there. */
export function openInCenter(id: string, component: string, title: string, params: Record<string, unknown>): void {
  const api = dockApi;
  if (!api) return;
  const existing = api.getPanel(id);
  if (existing) {
    existing.api.setActive();
    return;
  }
  const welcome = api.getPanel("welcome");
  const ref =
    welcome ??
    api.panels.find((p) => p.id.startsWith("editor:")) ??
    api.activePanel ??
    undefined;
  api.addPanel({
    id,
    component,
    title,
    params,
    position: ref ? { referencePanel: ref.id, direction: "within" } : undefined,
  });
  if (welcome && welcome.group.panels.length === 2) welcome.api.close();
}

export interface Dock {
  api: DockviewApi;
  toggle(side: Side): void;
  isHidden(side: Side): boolean;
  reset(): void;
}

export function createDock(el: HTMLElement, onToggle: (side: Side, visible: boolean) => void = () => {}): Dock {
  el.classList.add("dockview-theme-yantt");
  const api = createDockview(el, {
    theme: { name: "yantt", className: "dockview-theme-yantt" },
    createComponent: (o) => renderer(o.name),
  });

  dockApi = api;
  const group = (side: Side) => api.getPanel(PANEL_FOR[side])?.group;
  const isHidden = (side: Side): boolean => {
    const g = group(side);
    return g ? !g.api.isVisible : true;
  };
  let timer: ReturnType<typeof setTimeout> | undefined;
  const save = (): void => {
    clearTimeout(timer);
    timer = setTimeout(() => {
      try {
        const hidden = { left: isHidden("left"), right: isHidden("right"), bottom: isHidden("bottom") };
        localStorage.setItem(STORAGE_KEY, serialise(api.toJSON(), hidden));
      } catch {
        // storage unavailable: layout simply is not persisted
      }
    }, 500);
  };

  const build = (): void => {
    let raw: string | null = null;
    try {
      raw = localStorage.getItem(STORAGE_KEY);
    } catch {
      /* ignore */
    }
    const stored = parse(raw);
    let ok = false;
    if (stored) {
      try {
        api.fromJSON(stored.dockview as never);
        for (const s of ["left", "right", "bottom"] as const) {
          if (!group(s)) throw new Error(`missing panel ${PANEL_FOR[s]}`);
          group(s)?.api.setVisible(!stored.hidden[s]);
        }
        ok = true;
      } catch {
        ok = false;
      }
    }
    if (!ok) {
      api.clear();
      defaultLayout(api);
      if (raw !== null) toast("Layout reset (saved layout could not be restored)");
    }
  };
  build();
  api.onDidLayoutChange(save);

  return {
    api,
    isHidden,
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
        localStorage.removeItem(STORAGE_KEY);
      } catch {
        /* ignore */
      }
      api.clear();
      defaultLayout(api);
      for (const s of ["left", "right", "bottom"] as const) onToggle(s, !isHidden(s));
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
}
