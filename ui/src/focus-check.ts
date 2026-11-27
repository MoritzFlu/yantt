import { dispatch } from "./ipc";

/** Minimum time between two checks. */
export const FOCUS_CHECK_THROTTLE_MS = 1000;

/**
 * Asks the core to compare every open document with its file whenever the window
 * gets focus (a writer that swaps a file atomically can escape the file watcher).
 * Checks are at most one per `throttleMs`. Returns the function that was bound to the
 * focus events, and a remover.
 */
export function installFocusCheck(
  target: Window = window,
  now: () => number = Date.now,
  throttleMs: number = FOCUS_CHECK_THROTTLE_MS,
): { check: () => void; remove: () => void } {
  let last = -Infinity;
  const check = (): void => {
    const t = now();
    if (t - last < throttleMs) return;
    last = t;
    void dispatch({ type: "checkOpenDocs" }).catch(() => undefined);
  };
  const onVisible = (): void => {
    if (target.document.visibilityState === "visible") check();
  };
  target.addEventListener("focus", check);
  target.document.addEventListener("visibilitychange", onVisible);
  let offTauri: (() => void) | null = null;
  let removed = false;
  if ("__TAURI_INTERNALS__" in target) {
    void import("@tauri-apps/api/window")
      .then((m) => m.getCurrentWindow().onFocusChanged((e) => e.payload && check()))
      .then((off) => {
        if (removed) off();
        else offTauri = off;
      })
      .catch(() => undefined);
  }
  return {
    check,
    remove: () => {
      removed = true;
      target.removeEventListener("focus", check);
      target.document.removeEventListener("visibilitychange", onVisible);
      offTauri?.();
    },
  };
}
