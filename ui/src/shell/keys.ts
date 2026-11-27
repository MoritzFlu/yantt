import { commands, runCommand } from "../registry";

export function normalise(e: KeyboardEvent): string {
  const k = e.key.length === 1 ? e.key.toUpperCase() : e.key;
  return `${e.ctrlKey ? "Ctrl+" : ""}${e.altKey ? "Alt+" : ""}${e.shiftKey ? "Shift+" : ""}${k}`;
}

/** Canonical spelling of a key combination written by a user ("ctrl+alt+t" -> "Ctrl+Alt+T"). */
export function normaliseCombo(combo: string): string {
  const parts = combo.split("+").map((p) => p.trim());
  let key = parts.pop() ?? "";
  if (key === "" && parts.length > 0 && combo.trimEnd().endsWith("++")) key = "+";
  const mods = new Set(parts.map((m) => m.toLowerCase()));
  const k = key.length === 1 ? key.toUpperCase() : key.charAt(0).toUpperCase() + key.slice(1);
  return `${mods.has("ctrl") ? "Ctrl+" : ""}${mods.has("alt") ? "Alt+" : ""}${mods.has("shift") ? "Shift+" : ""}${k}`;
}

export interface KeyOverride {
  key: string;
  /** Command id; "" unbinds the key. */
  command: string;
}

let overrides: KeyOverride[] = [];

/** Installs the user's key overrides (from keymap.toml); later entries win. */
export function setKeymap(binds: ReadonlyArray<KeyOverride>): void {
  overrides = binds.map((b) => ({ key: normaliseCombo(b.key), command: b.command }));
}

/**
 * The effective key table (combination -> command id): each command's own
 * `keybinding`, changed by the overrides. A command with an override loses its
 * own key; an override with an empty command unbinds its key.
 */
export function keyTable(): Map<string, string> {
  const rebound = new Set(overrides.filter((o) => o.command !== "").map((o) => o.command));
  const table = new Map<string, string>();
  for (const c of commands.all()) {
    if (c.keybinding && !rebound.has(c.id)) table.set(normaliseCombo(c.keybinding), c.id);
  }
  for (const o of overrides) {
    if (o.command === "") table.delete(o.key);
    else table.set(o.key, o.command);
  }
  return table;
}

/** The key that runs command `id` now (what the palette shows), if any. */
export function bindingFor(id: string): string | undefined {
  for (const [combo, cmd] of keyTable()) if (cmd === id) return combo;
  return undefined;
}

/** Runs the command bound to the pressed key; returns true if handled. */
export function handleKey(e: KeyboardEvent): boolean {
  const id = keyTable().get(normalise(e));
  if (id === undefined || !commands.has(id)) return false;
  e.preventDefault();
  void runCommand(id);
  return true;
}

export function installKeybindings(target: Window | HTMLElement = window): () => void {
  const h = (e: Event) => handleKey(e as KeyboardEvent);
  target.addEventListener("keydown", h, true); // capture: before CodeMirror
  return () => target.removeEventListener("keydown", h, true);
}
