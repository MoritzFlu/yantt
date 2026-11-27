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

export function renderStatusBar(el: HTMLElement): void {
  target = el;
  el.replaceChildren(section("left"), section("right"));
}

/** Re-renders the status bar last passed to `renderStatusBar`. */
export function refreshStatusBar(): void {
  if (target) renderStatusBar(target);
}
