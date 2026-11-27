import { commands, runCommand } from "../registry";

export function normalise(e: KeyboardEvent): string {
  const k = e.key.length === 1 ? e.key.toUpperCase() : e.key;
  return `${e.ctrlKey ? "Ctrl+" : ""}${e.altKey ? "Alt+" : ""}${e.shiftKey ? "Shift+" : ""}${k}`;
}

/** Runs the command whose `keybinding` matches; returns true if handled. */
export function handleKey(e: KeyboardEvent): boolean {
  const combo = normalise(e);
  const cmd = commands.all().find((c) => c.keybinding === combo);
  if (!cmd) return false;
  e.preventDefault();
  void runCommand(cmd.id);
  return true;
}

export function installKeybindings(target: Window | HTMLElement = window): () => void {
  const h = (e: Event) => handleKey(e as KeyboardEvent);
  target.addEventListener("keydown", h, true); // capture: before CodeMirror
  return () => target.removeEventListener("keydown", h, true);
}
