export interface Shell {
  activity: HTMLElement;
  dock: HTMLElement;
  status: HTMLElement;
}

/** Builds the CSS-grid skeleton (see styles/shell.css) inside `root`. */
export function buildShell(root: HTMLElement): Shell {
  root.replaceChildren();
  const make = (cls: string): HTMLElement => {
    const el = document.createElement("div");
    el.className = cls;
    root.appendChild(el);
    return el;
  };
  return { activity: make("y-activity"), dock: make("y-dock"), status: make("y-status") };
}
