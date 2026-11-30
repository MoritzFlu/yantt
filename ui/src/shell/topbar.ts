import type { DockviewApi } from "dockview-core";
import { appState, onVaultChange } from "../app-state";
import { runCommand } from "../registry";
import { ensurePanel, type Dock } from "./dock";
import { icon, type IconName } from "./icons";
import { bindingFor } from "./keys";
import { terminalShown } from "../views/terminal";

/** The panels the segmented control toggles. */
export type SegmentId = "files" | "links" | "context" | "terminal";

interface SegmentDef {
  id: SegmentId;
  label: string;
  icon: IconName;
  title: string;
  /** Command whose key binding is appended to the tooltip. */
  command?: string;
}

const SEGMENTS: SegmentDef[] = [
  { id: "files", label: "Files", icon: "folder", title: "Toggle Explorer", command: "view.toggle.sidebar" },
  { id: "links", label: "Links", icon: "link", title: "Show Backlinks in the Context panel" },
  { id: "context", label: "Context", icon: "context", title: "Toggle Context panel (Outline, Backlinks, Tasks, Changes, Git)", command: "view.toggle.context" },
  { id: "terminal", label: "Terminal", icon: "terminal", title: "Toggle Terminal", command: "view.toggle.panel" },
];

const RIGHT_PANEL: Record<"links" | "context", string> = { links: "backlinks", context: "context" };

function button(cls: string, html: string, title: string): HTMLButtonElement {
  const b = document.createElement("button");
  b.type = "button";
  b.className = cls;
  b.title = title;
  b.setAttribute("aria-label", title);
  b.innerHTML = html;
  return b;
}

/** Whether the right group is showing panel `id` (visible and that tab active). */
function rightShows(api: DockviewApi, id: string): boolean {
  const p = api.getPanel(id);
  return !!p && p.group.api.isVisible && p.group.activePanel?.id === id;
}

/** Whether segment `id` is "on": its panel is present, visible and (for tabs) the active one. */
export function segmentActive(dock: Dock, id: SegmentId): boolean {
  switch (id) {
    case "files":
      return !dock.isHidden("left");
    case "terminal":
      return !dock.isHidden("bottom");
    default:
      return rightShows(dock.api, RIGHT_PANEL[id]);
  }
}

/** Toggles segment `id`; Links and Context share the context bar and switch its tab first. */
export function toggleSegment(dock: Dock, id: SegmentId): void {
  if (id === "files") return dock.toggle("left");
  if (id === "terminal") {
    dock.toggle("bottom");
    // F1: the first time it opens, a terminal is started (no PTY runs while it is hidden).
    if (!dock.isHidden("bottom")) terminalShown();
    return;
  }
  const panel = RIGHT_PANEL[id];
  if (rightShows(dock.api, panel)) return dock.toggle("right");
  if (dock.isHidden("right")) dock.toggle("right");
  ensurePanel(dock.api, panel)?.api.setActive();
}

export interface Topbar {
  /** Re-reads panel presence, the vault name and the quick-open key. */
  refresh(): void;
  /** Swaps the theme toggle icon for the given appearance. */
  setAppearance(appearance: "light" | "dark"): void;
}

function vaultName(): string {
  const v = appState.vault;
  if (!v) return "Open notes folder";
  return v.split("/").filter(Boolean).pop() ?? v;
}

/** Fills the top bar: vault switcher, panel segments, search field, theme and settings. */
export function buildTopbar(el: HTMLElement, dock: Dock): Topbar {
  el.replaceChildren();
  const vault = button("y-vault", "", "Open notes folder");
  const vaultLabel = document.createElement("span");
  vaultLabel.className = "y-vault-name";
  vault.append(
    Object.assign(document.createElement("span"), { className: "y-vault-icon", innerHTML: icon("folder", 15) }),
    vaultLabel,
    Object.assign(document.createElement("span"), { className: "y-vault-chev", innerHTML: icon("chevronDown", 14) }),
  );
  vault.addEventListener("click", () => void runCommand("vault.open").catch(() => undefined));

  const seg = document.createElement("div");
  seg.className = "y-segments";
  seg.setAttribute("role", "group");
  seg.setAttribute("aria-label", "Panels");
  const segButtons = new Map<SegmentId, HTMLButtonElement>();
  for (const s of SEGMENTS) {
    const b = button("y-segment", `${icon(s.icon, 14)}<span>${s.label}</span>`, s.title);
    b.dataset.segment = s.id;
    b.setAttribute("aria-pressed", "false");
    b.addEventListener("click", () => {
      toggleSegment(dock, s.id);
      refresh();
    });
    segButtons.set(s.id, b);
    seg.append(b);
  }

  const search = button("y-search", "", "Go to File");
  const searchKey = document.createElement("kbd");
  searchKey.className = "y-search-key";
  search.append(
    Object.assign(document.createElement("span"), { className: "y-search-icon", innerHTML: icon("search", 14) }),
    Object.assign(document.createElement("span"), { className: "y-search-text", textContent: "Search notes and commands" }),
    searchKey,
  );
  search.addEventListener("click", () => void runCommand("workbench.quickOpen").catch(() => undefined));

  const theme = button("y-icon-btn y-theme-btn", icon("moon", 16), "Toggle light/dark theme");
  theme.addEventListener("click", () => void runCommand("theme.toggle").catch(() => undefined));
  const settings = button("y-icon-btn y-settings-btn", icon("settings", 16), "Settings (Ctrl+,)");
  settings.addEventListener("click", () => void runCommand("preferences.settings").catch(() => undefined));
  const right = document.createElement("div");
  right.className = "y-topbar-right";
  right.append(theme, settings);

  const left = document.createElement("div");
  left.className = "y-topbar-left";
  left.append(vault);
  const mid = document.createElement("div");
  mid.className = "y-topbar-mid";
  mid.append(seg);
  const centre = document.createElement("div");
  centre.className = "y-topbar-centre";
  centre.append(search);
  el.append(left, mid, centre, right);

  function refresh(): void {
    for (const [id, b] of segButtons) {
      const on = segmentActive(dock, id);
      b.classList.toggle("active", on);
      b.setAttribute("aria-pressed", String(on));
      const def = SEGMENTS.find((x) => x.id === id)!;
      const key = def.command ? bindingFor(def.command) : undefined;
      b.title = key ? `${def.title} (${key})` : def.title;
      b.setAttribute("aria-label", def.title);
    }
    vaultLabel.textContent = vaultName();
    vault.title = appState.vault ?? "Open notes folder";
    searchKey.textContent = bindingFor("workbench.quickOpen") ?? "";
    searchKey.hidden = searchKey.textContent === "";
  }
  const sub = [dock.api.onDidLayoutChange(refresh), dock.api.onDidActivePanelChange(refresh), dock.api.onDidRemovePanel(refresh)];
  onVaultChange(refresh);
  void sub;
  refresh();
  return {
    refresh,
    setAppearance(a) {
      // Shows the icon of the theme a click leads to.
      theme.innerHTML = icon(a === "dark" ? "sun" : "moon", 16);
    },
  };
}
