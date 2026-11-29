export interface Shell {
  topbar: HTMLElement;
  dock: HTMLElement;
}

/** Builds the CSS-grid skeleton (see styles/shell.css) inside `root`. */
export function buildShell(root: HTMLElement): Shell {
  root.replaceChildren();
  const make = (tag: string, cls: string): HTMLElement => {
    const el = document.createElement(tag);
    el.className = cls;
    root.appendChild(el);
    return el;
  };
  return { topbar: make("header", "y-topbar"), dock: make("div", "y-dock") };
}
