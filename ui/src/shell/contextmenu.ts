import "../styles/contextmenu.css";

export interface MenuItem {
  id: string;
  label: string;
  disabled?: boolean;
  /** Runs after the menu closed (focus is back on the opener). */
  run?: () => void;
  /** A key label shown at the right; pressing that key picks the item. */
  accel?: string;
  /** Marks the current choice (a check at the left). */
  current?: boolean;
  /** Draws a separator line before this item. */
  separatorBefore?: boolean;
}

export interface OpenMenuOptions {
  /** Where focus returns when the menu closes without a pick that moves it. */
  returnFocus?: HTMLElement | null;
  root?: HTMLElement;
  label?: string;
}

let current: (() => void) | null = null;

/** Closes the open menu, if any. */
export function closeContextMenu(): void {
  current?.();
}

/** Position of a menu opened from the keyboard: below the start of `el`. */
export function anchorOf(el: HTMLElement): { x: number; y: number } {
  const r = el.getBoundingClientRect();
  return { x: r.left + 16, y: r.bottom };
}

/** True for the keys that open a context menu (Menu key, Shift+F10). */
export function isMenuKey(e: KeyboardEvent): boolean {
  return e.key === "ContextMenu" || (e.key === "F10" && e.shiftKey);
}

/**
 * Opens an accessible context menu (role=menu) at `at`: Arrow keys move, Home/End jump,
 * Enter/Space pick, Esc closes and returns focus. Returns a function that closes it.
 */
export function openContextMenu(items: MenuItem[], at: { x: number; y: number }, opts: OpenMenuOptions = {}): () => void {
  closeContextMenu();
  const root = opts.root ?? document.body;
  const returnTo = opts.returnFocus ?? (document.activeElement as HTMLElement | null);
  const menu = document.createElement("div");
  menu.className = "y-menu";
  menu.setAttribute("role", "menu");
  if (opts.label) menu.setAttribute("aria-label", opts.label);
  menu.tabIndex = -1;
  const els: HTMLElement[] = [];
  for (const it of items) {
    if (it.separatorBefore) {
      const sep = document.createElement("div");
      sep.className = "y-menu-sep";
      sep.setAttribute("role", "separator");
      menu.append(sep);
    }
    const el = document.createElement("div");
    el.className = "y-menu-item";
    el.setAttribute("role", "menuitem");
    el.dataset.id = it.id;
    el.textContent = it.label;
    if (it.accel) {
      const k = document.createElement("kbd");
      k.className = "y-menu-accel";
      k.textContent = it.accel;
      el.append(k);
    }
    if (it.current) el.setAttribute("aria-current", "true");
    el.tabIndex = -1;
    if (it.disabled) el.setAttribute("aria-disabled", "true");
    el.addEventListener("mouseenter", () => {
      if (!it.disabled) focusItem(els.indexOf(el));
    });
    el.addEventListener("click", (e) => {
      e.stopPropagation();
      if (!it.disabled) pick(it);
    });
    menu.append(el);
    els.push(el);
  }
  let closed = false;
  const close = (restoreFocus = true): void => {
    if (closed) return;
    closed = true;
    if (current === closeFn) current = null;
    document.removeEventListener("mousedown", onOutside, true);
    window.removeEventListener("blur", closeFn);
    menu.remove();
    if (restoreFocus && returnTo && returnTo.isConnected) returnTo.focus();
  };
  const closeFn = (): void => close();
  const pick = (it: MenuItem): void => {
    close();
    it.run?.();
  };
  const enabled = (): number[] => els.map((_, i) => i).filter((i) => !items[i]!.disabled);
  const focusItem = (i: number): void => {
    els.forEach((e, j) => {
      e.classList.toggle("focused", j === i);
      e.tabIndex = j === i ? 0 : -1;
    });
    els[i]?.focus();
  };
  const onOutside = (e: MouseEvent): void => {
    if (!menu.contains(e.target as Node)) close(false);
  };
  menu.addEventListener("keydown", (e) => {
    const ok = enabled();
    if (ok.length === 0 && e.key !== "Escape") return;
    const at = els.findIndex((x) => x === document.activeElement);
    const pos = ok.indexOf(at);
    const stop = (): void => {
      e.preventDefault();
      e.stopPropagation();
    };
    switch (e.key) {
      case "ArrowDown":
        stop();
        focusItem(ok[(pos + 1) % ok.length]!);
        break;
      case "ArrowUp":
        stop();
        focusItem(ok[(pos <= 0 ? ok.length : pos) - 1]!);
        break;
      case "Home":
        stop();
        focusItem(ok[0]!);
        break;
      case "End":
        stop();
        focusItem(ok[ok.length - 1]!);
        break;
      case "Enter":
      case " ":
        stop();
        if (pos >= 0) pick(items[at]!);
        break;
      case "Escape":
        stop();
        close();
        break;
      case "Tab":
        stop();
        close();
        break;
      default: {
        // A key label picks its item (the statuses menu: `o`, `i`, `d`).
        if (e.ctrlKey || e.metaKey || e.altKey || e.key.length !== 1) break;
        const hit = items.find((x) => !x.disabled && x.accel !== undefined && x.accel.toLowerCase() === e.key.toLowerCase());
        if (hit) {
          stop();
          pick(hit);
        }
      }
    }
  });
  root.append(menu);
  const w = window.innerWidth || 1024;
  const h = window.innerHeight || 768;
  const r = menu.getBoundingClientRect();
  menu.style.left = `${Math.max(0, Math.min(at.x, w - (r.width || 220) - 4))}px`;
  menu.style.top = `${Math.max(0, Math.min(at.y, h - (r.height || 200) - 4))}px`;
  document.addEventListener("mousedown", onOutside, true);
  window.addEventListener("blur", closeFn);
  current = closeFn;
  const first = enabled()[0];
  if (first !== undefined) focusItem(first);
  else menu.focus();
  return closeFn;
}
