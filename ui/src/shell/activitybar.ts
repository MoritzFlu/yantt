import { runCommand } from "../registry";

// Lucide icons (ISC licence), 24x24 viewBox, inner markup only.
const ICONS: Record<string, string> = {
  explorer:
    '<path d="M20 7h-3a2 2 0 0 1-2-2V2"/><path d="M9 18a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h7l4 4v10a2 2 0 0 1-2 2Z"/><path d="M3 7.6v12.8A1.6 1.6 0 0 0 4.6 22h9.8"/>',
  search: '<circle cx="11" cy="11" r="8"/><path d="m21 21-4.3-4.3"/>',
  git: '<line x1="6" x2="6" y1="3" y2="15"/><circle cx="18" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><path d="M18 9a9 9 0 0 1-9 9"/>',
  settings:
    '<path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z"/><circle cx="12" cy="12" r="3"/>',
};

const TOP = [
  { id: "explorer", title: "Explorer" },
  { id: "search", title: "Search" },
  { id: "git", title: "Git" },
];
const BOTTOM = [{ id: "settings", title: "Settings" }];

function item(id: string, title: string, onSelect: (id: string) => void): HTMLButtonElement {
  const b = document.createElement("button");
  b.className = "y-activity-item";
  b.dataset.view = id;
  b.title = title;
  b.innerHTML = `<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round">${ICONS[id]}</svg>`;
  b.addEventListener("click", () => {
    onSelect(id);
    void runCommand(`view.toggle.${id}`).catch(() => undefined);
  });
  return b;
}

export function buildActivityBar(el: HTMLElement, onSelect: (id: string) => void = () => {}): void {
  el.replaceChildren();
  const top = document.createElement("div");
  top.className = "y-activity-top";
  top.append(...TOP.map((i) => item(i.id, i.title, onSelect)));
  const bottom = document.createElement("div");
  bottom.className = "y-activity-bottom";
  bottom.append(...BOTTOM.map((i) => item(i.id, i.title, onSelect)));
  el.append(top, bottom);
}

export function setActiveItem(el: HTMLElement, id: string, active: boolean): void {
  el.querySelector(`.y-activity-item[data-view="${id}"]`)?.classList.toggle("active", active);
}
