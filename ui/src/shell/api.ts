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
    api.panels.find((p) => p.id === "settings" || p.id.startsWith("textfile:")) ??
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
