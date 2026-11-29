import type { EditorView } from "@codemirror/view";
import { SNAPS, type Align, applyImageChange, imageAt, snapWidth, stepWidth } from "./image-edit";
import { toast } from "../../../shell/toast";

/** Content width of the editor: what "100 %" means. */
export function containerWidth(view: EditorView): number {
  const c = view.contentDOM;
  const cs = getComputedStyle(c);
  return c.clientWidth - (parseFloat(cs.paddingLeft) || 0) - (parseFloat(cs.paddingRight) || 0);
}

function widgetFor(view: EditorView, pos: number): HTMLElement | null {
  for (const el of view.dom.querySelectorAll<HTMLElement>(".y-img[data-y-controls]")) {
    try {
      if (view.posAtDOM(el) === pos) return el;
    } catch {
      /* detached */
    }
  }
  return null;
}

/** Whether the keyboard mode (Enter on a selected image) is on; survives the rebuild of the widget. */
let keyMode = false;

/** Edits the image at `pos` and puts the focus back on its (rebuilt) widget. */
function change(view: EditorView, pos: number, ch: Parameters<typeof applyImageChange>[2]): boolean {
  const ok = applyImageChange(view, pos, ch);
  if (!ok) {
    toast("This image cannot be resized here (it has a title or special characters); edit its source.");
    return false;
  }
  // The edit replaces the widget: find the new one at the same place.
  setTimeout(() => {
    const el = widgetFor(view, pos) ?? widgetFor(view, imageAt(view.state, pos)?.to ?? -1);
    if (el) {
      el.classList.toggle("y-img-keys", keyMode);
      el.focus();
    }
  }, 0);
  return true;
}

/** Handles a key of the image keyboard mode; true if it was one. */
export function imageKey(view: EditorView, pos: number, key: string, current: { width: string | null; align: Align | null }): boolean {
  const k = key.toLowerCase();
  const set = (ch: Parameters<typeof applyImageChange>[2]): true => {
    change(view, pos, ch);
    return true;
  };
  if (k === "+" || k === "=") {
    const w = stepWidth(current.width, 1, containerWidth(view));
    return w ? set({ width: w }) : true;
  }
  if (k === "-" || k === "_") {
    const w = stepWidth(current.width, -1, containerWidth(view));
    return w ? set({ width: w }) : true;
  }
  if (k >= "1" && k <= "4") return set({ width: `${SNAPS[Number(k) - 1]}%` });
  if (k === "l") return set({ align: current.align === "left" ? null : "left" });
  if (k === "c") return set({ align: current.align === "center" ? null : "center" });
  if (k === "r") return set({ align: current.align === "right" ? null : "right" });
  return false;
}

/**
 * Adds the resize handle, the align buttons and the keyboard mode to an image widget.
 * Enter on the focused image switches the keyboard mode on or off; in it `+` `-` step the
 * width, `1`-`4` set 25/50/75/100 %, `l` `c` `r` align, Escape returns to the text.
 */
export function attachImageControls(view: EditorView, wrap: HTMLElement, img: HTMLImageElement, current: { width: string | null; align: Align | null }): void {
  wrap.dataset.yControls = "1";
  wrap.tabIndex = -1;
  wrap.setAttribute("role", "img");
  wrap.setAttribute("aria-label", `${img.alt || "Image"} (Enter: resize with the keyboard)`);
  const pos = (): number => view.posAtDOM(wrap);

  const bar = document.createElement("span");
  bar.className = "y-img-bar";
  bar.contentEditable = "false";
  for (const [a, label, glyph] of [["left", "Align left", "⇤"], ["center", "Align center", "↔"], ["right", "Align right", "⇥"]] as const) {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "y-img-align";
    b.dataset.align = a;
    b.title = label;
    b.setAttribute("aria-label", label);
    b.setAttribute("aria-pressed", String(current.align === a));
    b.textContent = glyph;
    b.addEventListener("mousedown", (e) => e.preventDefault());
    b.addEventListener("click", (e) => {
      e.preventDefault();
      e.stopPropagation();
      change(view, pos(), { align: current.align === a ? null : a });
    });
    bar.append(b);
  }
  const handle = document.createElement("span");
  handle.className = "y-img-handle";
  handle.title = "Drag to resize (snaps to 25/50/75/100 %; Alt: free)";
  handle.setAttribute("aria-hidden", "true");
  handle.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    const startX = e.clientX;
    const startW = img.getBoundingClientRect().width;
    const before = { wrap: wrap.style.width, img: img.style.width };
    const sign = wrap.classList.contains("y-img-right") ? -1 : 1;
    handle.setPointerCapture?.(e.pointerId);
    wrap.classList.add("y-img-dragging");
    const move = (m: PointerEvent): void => {
      wrap.style.width = `${Math.max(16, startW + sign * (m.clientX - startX))}px`;
      img.style.width = "100%";
    };
    const end = (u: PointerEvent): void => {
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", end);
      handle.removeEventListener("pointercancel", end);
      wrap.classList.remove("y-img-dragging");
      const w = img.getBoundingClientRect().width;
      const width = u.type === "pointercancel" ? null : snapWidth(w, containerWidth(view), u.altKey);
      wrap.style.width = before.wrap;
      img.style.width = before.img;
      if (width !== null && width !== current.width) change(view, pos(), { width });
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", end);
    handle.addEventListener("pointercancel", end);
  });
  wrap.addEventListener("mousedown", () => wrap.focus());
  wrap.addEventListener("keydown", (e) => {
    if (e.target !== wrap || e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.key === "Enter") {
      e.preventDefault();
      keyMode = !keyMode;
      wrap.classList.toggle("y-img-keys", keyMode);
    } else if (e.key === "Escape") {
      e.preventDefault();
      keyMode = false;
      wrap.classList.remove("y-img-keys");
      view.focus();
    } else if (keyMode && imageKey(view, pos(), e.key, current)) {
      e.preventDefault();
    }
  });
  wrap.addEventListener("blur", () => {
    // Leaving the image (not through a rebuild) ends the keyboard mode.
    setTimeout(() => {
      if (!wrap.isConnected || document.activeElement === wrap) return;
      if (!view.dom.querySelector(".y-img-keys:focus")) keyMode = false;
    }, 50);
  });
  wrap.append(bar, handle);
}

/** Enter with the selection on exactly one image: focus its widget and start the keyboard mode. */
export function enterImageMode(view: EditorView): boolean {
  const s = view.state.selection.main;
  if (s.empty) return false;
  const at = imageAt(view.state, s.from);
  if (!at || at.from !== s.from || at.to !== s.to) return false;
  const el = widgetFor(view, s.from);
  if (!el) return false;
  keyMode = true;
  el.classList.add("y-img-keys");
  el.focus();
  return true;
}
