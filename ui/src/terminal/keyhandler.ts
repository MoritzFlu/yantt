import { terminalKeyPolicy } from "../shell/keys";

/**
 * The key filter of an xterm instance (`attachCustomKeyEventHandler`): returns
 * false for keys xterm must ignore. Policy D49: the terminal gets every key except
 * Ctrl+Shift+* chords and `global` command keys, which the application handles
 * (see `terminalKeyPolicy`). Ctrl+Shift+C copies the selection; Ctrl+Shift+V is
 * left to the browser, whose paste event xterm handles (bracketed paste aware).
 */
export function terminalKeyHandler(
  selection: () => string,
  notify: (msg: string) => void,
  writeClipboard: (text: string) => Promise<void> | undefined = (t) => navigator.clipboard?.writeText(t),
): (e: KeyboardEvent) => boolean {
  return (e) => {
    const k = e.key.toLowerCase();
    if (e.ctrlKey && e.shiftKey && !e.altKey && !e.metaKey && (k === "c" || k === "v")) {
      if (k === "c" && e.type === "keydown") {
        const text = selection();
        if (text !== "") {
          e.preventDefault();
          void (writeClipboard(text) ?? Promise.reject(new Error("no clipboard"))).catch(() => notify("Cannot copy to the clipboard"));
        }
      }
      return false;
    }
    return terminalKeyPolicy(e) === "terminal";
  };
}
