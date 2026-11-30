import type { DockviewApi } from "dockview-core";

let dockApi: DockviewApi | undefined;

/** Called by the dock once it exists. */
export function setDockApi(api: DockviewApi | undefined): void {
  dockApi = api;
}

export function getDockApi(): DockviewApi | undefined {
  return dockApi;
}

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
    api.panels.find((p) => p.id === "settings" || p.id.startsWith("textfile:"));
  // No editor area left (the last note was closed or deleted): open beside the Explorer, not as one of its tabs.
  const explorer = api.getPanel("explorer");
  const position = ref
    ? { referencePanel: ref.id, direction: "within" as const }
    : explorer
      ? { referencePanel: explorer.id, direction: "right" as const }
      : api.activePanel
        ? { referencePanel: api.activePanel.id, direction: "within" as const }
        : undefined;
  api.addPanel({ id, component, title, params, position });
  if (welcome && welcome.group.panels.length === 2) welcome.api.close();
}

/** Closes (and thereby disposes) every panel whose id starts with the given prefix. */
export function closePanelsWithPrefix(prefix: string): void {
  const api = dockApi;
  if (!api) return;
  for (const p of [...api.panels]) if (p.id.startsWith(prefix)) p.api.close();
}

/** Closes one panel by id (disposing its view). */
export function closePanel(id: string): void {
  dockApi?.getPanel(id)?.api.close();
}

/** Updates a panel's tab title and parameters (the panel id stays). */
export function retitlePanel(id: string, title: string, params: Record<string, unknown>): void {
  const p = dockApi?.getPanel(id);
  if (!p) return;
  p.api.setTitle(title);
  p.api.updateParameters(params);
}

/** Sets a panel's tab title only (the params stay). */
export function setPanelTitle(id: string, title: string): void {
  const p = dockApi?.getPanel(id);
  if (p && p.title !== title) p.api.setTitle(title);
}

/** The tab element of a panel (for a class or a listener), if dockview has built it. */
export function tabElement(id: string): HTMLElement | null {
  const p = dockApi?.getPanel(id);
  return (p?.view as unknown as { tab?: { element?: HTMLElement } } | undefined)?.tab?.element ?? null;
}
