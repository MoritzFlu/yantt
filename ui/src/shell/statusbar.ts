import type { DockviewApi, DockviewGroupPanel } from "dockview-core";
import { statusItems, type StatusItem } from "../registry";

let target: HTMLElement | null = null;

function section(side: "left" | "right"): HTMLElement {
  const sec = document.createElement("div");
  sec.className = `y-status-${side}`;
  const items = statusItems
    .all()
    .filter((i) => i.side === side)
    .sort((a, b) => b.priority - a.priority);
  for (const it of items) sec.appendChild(renderItem(it));
  return sec;
}

function renderItem(it: StatusItem): HTMLElement {
  const el = document.createElement("span");
  el.className = "y-status-item";
  el.dataset.id = it.id;
  it.render(el);
  if (it.onClick) {
    el.classList.add("clickable");
    el.addEventListener("click", it.onClick);
  }
  return el;
}

/** Renders the registered status items into `el` (the status pill); hidden while all are empty. */
export function renderStatusBar(el: HTMLElement): void {
  target = el;
  el.replaceChildren(section("left"), section("right"));
  el.hidden = ![...el.querySelectorAll(".y-status-item")].some((i) => (i.textContent ?? "") !== "" || i.children.length > 0);
}

/** Re-renders the status pill last passed to `renderStatusBar`. */
export function refreshStatusBar(): void {
  if (target) renderStatusBar(target);
}

const isEditorish = (p: { id: string }): boolean => p.id.startsWith("editor:") || p.id === "welcome";

/** The group the pill belongs to: the active panel's if it holds editors, else the first editor group. */
function pillGroup(api: DockviewApi): DockviewGroupPanel | undefined {
  const active = api.activePanel;
  if (active && isEditorish(active) && active.group.api.isVisible) return active.group;
  const lastEditor = api.groups.find((g) => g.api.isVisible && g.panels.some(isEditorish));
  return lastEditor;
}

/**
 * Creates the status pill and keeps it in the bottom-right corner of the active editor group.
 * Returns the pill element (already rendered).
 */
export function mountStatusPill(api: DockviewApi): HTMLElement {
  const pill = document.createElement("div");
  pill.className = "y-status-pill";
  pill.setAttribute("role", "status");
  renderStatusBar(pill);
  let lastGroup: DockviewGroupPanel | undefined;
  let lastActive: DockviewGroupPanel | undefined;
  const place = (): void => {
    const g = pillGroup(api) ?? lastActive;
    if (g) lastActive = g;
    if (!g) {
      pill.remove();
      lastGroup = undefined;
      return;
    }
    if (g !== lastGroup || pill.parentElement !== g.element) {
      g.element.appendChild(pill);
      lastGroup = g;
    }
  };
  api.onDidActivePanelChange(place);
  api.onDidActivePanelChange(refreshStatusBar); // the pill follows the active editor
  api.onDidLayoutChange(place);
  place();
  return pill;
}
