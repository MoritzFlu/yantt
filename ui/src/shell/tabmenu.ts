import type { DockviewApi } from "dockview-core";
import { commands } from "../registry";
import { getDockApi, tabElement } from "./api";
import { openContextMenu, type MenuItem } from "./contextmenu";
import { pinPreview, previewPanelId } from "../views/editor";

export type CloseKind = "others" | "right" | "all";

/** Panels of the main area: notes, plain-text files, Settings and a command's output. */
export function isMainPanel(id: string): boolean {
  return id.startsWith("editor:") || id.startsWith("textfile:") || id === "settings" || id === "command-output";
}

/**
 * The panels a tab command closes. `tabs` are the ids of one group in tab order; only main-area
 * panels are ever closed (a stray side panel or the Welcome tab stays).
 */
export function panelsToClose(tabs: string[], target: string, kind: CloseKind): string[] {
  const main = tabs.filter(isMainPanel);
  switch (kind) {
    case "all":
      return main;
    case "others":
      return main.filter((id) => id !== target);
    case "right": {
      const i = tabs.indexOf(target);
      return i < 0 ? [] : tabs.slice(i + 1).filter(isMainPanel);
    }
  }
}

/** Closes through the panel's own close path (its view flushes unsaved edits on dispose). */
function closeKind(api: DockviewApi, target: string, kind: CloseKind): void {
  const group = api.getPanel(target)?.group;
  if (!group) return;
  for (const id of panelsToClose(group.panels.map((p) => p.id), target, kind)) api.getPanel(id)?.api.close();
}

function menuItems(api: DockviewApi, id: string): MenuItem[] {
  const tabs = api.getPanel(id)?.group.panels.map((p) => p.id) ?? [];
  const items: MenuItem[] = [
    { id: "close", label: "Close", run: () => api.getPanel(id)?.api.close() },
    { id: "others", label: "Close Others", disabled: panelsToClose(tabs, id, "others").length === 0, run: () => closeKind(api, id, "others") },
    { id: "right", label: "Close to the Right", disabled: panelsToClose(tabs, id, "right").length === 0, run: () => closeKind(api, id, "right") },
    { id: "all", label: "Close All", run: () => closeKind(api, id, "all") },
  ];
  if (previewPanelId() === id) items.push({ id: "keep", label: "Keep Open", separatorBefore: true, run: () => pinPreview(id) });
  return items;
}

/** Right-click on a main-area tab opens the tab menu. */
export function installTabMenu(el: HTMLElement, api: DockviewApi): void {
  el.addEventListener("contextmenu", (e) => {
    const tab = (e.target as HTMLElement | null)?.closest?.(".dv-tab");
    if (!tab) return;
    const p = api.panels.find((x) => {
      const t = tabElement(x.id);
      return t !== null && (t === tab || tab.contains(t));
    });
    if (!p || !isMainPanel(p.id)) return;
    e.preventDefault();
    openContextMenu(menuItems(api, p.id), { x: e.clientX, y: e.clientY }, { label: "Tab actions" });
  });
}

export function registerTabCommands(): void {
  const reg = (id: string, title: string, kind: CloseKind): void => {
    if (commands.has(id)) return;
    commands.register(id, {
      id,
      title,
      when: () => {
        const p = getDockApi()?.activePanel;
        return !!p && isMainPanel(p.id);
      },
      run: () => {
        const api = getDockApi();
        const p = api?.activePanel;
        if (api && p) closeKind(api, p.id, kind);
      },
    });
  };
  reg("view.tabs.closeOthers", "View: Close Other Tabs", "others");
  reg("view.tabs.closeRight", "View: Close Tabs to the Right", "right");
  reg("view.tabs.closeAll", "View: Close All Tabs", "all");
}
