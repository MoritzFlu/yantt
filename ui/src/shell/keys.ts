import { commands, runCommand } from "../registry";

export function normalise(e: KeyboardEvent): string {
  const k = e.key.length === 1 ? e.key.toUpperCase() : e.key;
  return `${e.ctrlKey ? "Ctrl+" : ""}${e.altKey ? "Alt+" : ""}${e.shiftKey ? "Shift+" : ""}${k}`;
}

/** Canonical spelling of a key combination written by a user ("ctrl+alt+t" -> "Ctrl+Alt+T"). */
export function normaliseCombo(combo: string): string {
  const t = combo.trim();
  // A chord is several strokes separated by spaces ("ctrl+k z" -> "Ctrl+K Z").
  if (/\s/.test(t) && !t.endsWith("+")) return t.split(/\s+/).map(normaliseStroke).join(" ");
  return normaliseStroke(t);
}

function normaliseStroke(combo: string): string {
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

/** Whether the focus is inside a terminal (an xterm container marked `.y-term`). */
export function inTerminal(target: EventTarget | null): boolean {
  return target instanceof Element && target.closest(".y-term") !== null;
}

/**
 * D49 key policy for a focused terminal: the terminal gets every key (readline's
 * Alt+B/F/D, Ctrl+K, Ctrl+W, ...) except Ctrl+Shift+* chords (Ctrl+Shift+C/V are
 * copy and paste of the terminal itself) and the keys of commands flagged `global`
 * (the palette and quick open).
 */
export function terminalKeyPolicy(e: KeyboardEvent): "app" | "terminal" {
  if (e.ctrlKey && e.shiftKey && !e.altKey && !MODIFIER_KEYS.has(e.key)) return "app";
  const id = keyTable().get(normalise(e));
  return id !== undefined && commands.get(id)?.global === true ? "app" : "terminal";
}

let capture: ((e: KeyboardEvent) => void) | null = null;

/** While set, every keydown goes to `f` instead of running a command (recording a new key). */
export function setKeyCapture(f: ((e: KeyboardEvent) => void) | null): void {
  capture = f;
}

/** How long the first stroke of a chord (Ctrl+K) waits for the second. */
export const CHORD_TIMEOUT_MS = 1500;
const MODIFIER_KEYS = new Set(["Control", "Shift", "Alt", "Meta", "AltGraph"]);
let armed: { first: string; timer: ReturnType<typeof setTimeout> } | null = null;

/** The pending first stroke of a chord, if one is armed. */
export function pendingChord(): string | null {
  return armed?.first ?? null;
}

/** Disarms a pending chord. */
export function disarmChord(): void {
  if (armed) clearTimeout(armed.timer);
  armed = null;
}

/**
 * Runs the command bound to the pressed key; returns true if handled.
 * Chords: a first stroke that starts a bound chord ("Ctrl+K" of "Ctrl+K Z") arms
 * for CHORD_TIMEOUT_MS; the next stroke is matched as "<first> <stroke>".
 * Escape and a matching second stroke are consumed; a timeout or a stroke
 * that matches no chord disarms and is left to the editor (not prevented), so
 * typing after a stray Ctrl+K is not swallowed. Modifier-only keydowns are
 * ignored while armed, and IME composition events (isComposing, keyCode 229)
 * are ignored entirely.
 */
export function handleKey(e: KeyboardEvent): boolean {
  if (capture) {
    // A key-recording session (Settings > Keybindings) gets every key, nothing runs.
    e.preventDefault();
    e.stopPropagation();
    capture(e);
    return true;
  }
  if (e.isComposing || e.keyCode === 229) return false;
  if (MODIFIER_KEYS.has(e.key)) return false;
  if (inTerminal(e.target) && terminalKeyPolicy(e) === "terminal") return false;
  const stroke = normalise(e);
  const table = keyTable();
  if (armed) {
    const first = armed.first;
    disarmChord();
    const id = table.get(`${first} ${stroke}`);
    if (id !== undefined && commands.has(id)) {
      e.preventDefault();
      void runCommand(id);
      return true;
    }
    if (stroke === "Escape") {
      e.preventDefault();
      return true;
    }
    return false;
  }
  for (const combo of table.keys()) {
    if (combo.startsWith(stroke + " ")) {
      e.preventDefault();
      armed = { first: stroke, timer: setTimeout(disarmChord, CHORD_TIMEOUT_MS) };
      return true;
    }
  }
  const id = table.get(stroke);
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
