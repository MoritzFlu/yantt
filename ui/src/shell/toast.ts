/** Time an info toast stays. */
export const INFO_MS = 3000;

function container(): HTMLElement {
  let c = document.getElementById("y-toasts");
  if (!c) {
    c = document.createElement("div");
    c.id = "y-toasts";
    c.className = "y-toasts";
    c.setAttribute("aria-live", "polite");
    document.body.appendChild(c);
  }
  return c;
}

/** An info toast: it disappears after `ms`. */
export function toast(msg: string, ms = INFO_MS): void {
  const el = document.createElement("div");
  el.className = "y-toast";
  el.textContent = msg;
  container().appendChild(el);
  setTimeout(() => el.remove(), ms);
}

let escInstalled = false;

function dismissLatestError(e: KeyboardEvent): void {
  if (e.key !== "Escape" || e.defaultPrevented) return;
  const all = document.querySelectorAll<HTMLElement>(".y-toast-error");
  const last = all[all.length - 1];
  if (!last) return;
  last.remove();
  e.preventDefault();
}

/**
 * An error toast: it stays until dismissed (the × button or Esc). Say what happened
 * in `what` and, where the user can do something about it, what to do next in `next`.
 */
export function toastError(what: string, next?: string): void {
  const el = document.createElement("div");
  el.className = "y-toast y-toast-error";
  el.setAttribute("role", "alert");
  const text = document.createElement("span");
  text.className = "y-toast-text";
  text.textContent = next ? `${what.replace(/\.?$/, ".")} ${next}` : what;
  const close = document.createElement("button");
  close.type = "button";
  close.className = "y-toast-close";
  close.textContent = "×";
  close.title = "Dismiss (Esc)";
  close.setAttribute("aria-label", "Dismiss");
  close.addEventListener("click", () => el.remove());
  el.append(text, close);
  container().appendChild(el);
  if (!escInstalled) {
    escInstalled = true;
    document.addEventListener("keydown", dismissLatestError);
  }
}

export interface ToastAction {
  label: string;
  run: () => void;
}

/**
 * A toast with one action button ("Undo", "Remove duplicate"). It disappears after `ms`
 * (or stays until dismissed when `ms` is omitted); the action also dismisses it.
 */
export function toastAction(msg: string, action: ToastAction, opts: { ms?: number; error?: boolean } = {}): HTMLElement {
  const el = document.createElement("div");
  el.className = opts.error ? "y-toast y-toast-error y-toast-act" : "y-toast y-toast-act";
  if (opts.error) el.setAttribute("role", "alert");
  const text = document.createElement("span");
  text.className = "y-toast-text";
  text.textContent = msg;
  const btn = document.createElement("button");
  btn.type = "button";
  btn.className = "y-toast-action";
  btn.textContent = action.label;
  btn.addEventListener("click", () => {
    el.remove();
    action.run();
  });
  const close = document.createElement("button");
  close.type = "button";
  close.className = "y-toast-close";
  close.textContent = "×";
  close.title = "Dismiss";
  close.setAttribute("aria-label", "Dismiss");
  close.addEventListener("click", () => el.remove());
  el.append(text, btn, close);
  container().appendChild(el);
  if (opts.ms !== undefined) setTimeout(() => el.remove(), opts.ms);
  return el;
}
