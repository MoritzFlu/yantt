export type CssVars = ReadonlyArray<readonly [string, string]>;

const warned = new Set<string>();

export function applyTheme(vars: CssVars, root: HTMLElement = document.documentElement): void {
  for (const [name, value] of vars) {
    if (!name.startsWith("--y-") && !name.startsWith("--dv-")) {
      if (!warned.has(name)) {
        warned.add(name);
        console.warn(`ignoring theme variable: ${name}`);
      }
      continue;
    }
    root.style.setProperty(name, value);
  }
}

export interface XtermTheme {
  foreground: string;
  background: string;
  cursor: string;
  selectionBackground: string;
  black: string;
  red: string;
  green: string;
  yellow: string;
  blue: string;
  magenta: string;
  cyan: string;
  white: string;
  brightBlack: string;
  brightRed: string;
  brightGreen: string;
  brightYellow: string;
  brightBlue: string;
  brightMagenta: string;
  brightCyan: string;
  brightWhite: string;
}

let currentXterm: XtermTheme | null = null;

export function setXtermTheme(t: XtermTheme | null): void {
  currentXterm = t;
}

export function xtermTheme(): XtermTheme | null {
  return currentXterm;
}

export function prefersDark(): boolean {
  return window.matchMedia?.("(prefers-color-scheme: dark)").matches ?? true;
}

const XTERM_KEYS = [
  "foreground", "background", "cursor", "selectionBackground",
  "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
  "brightBlack", "brightRed", "brightGreen", "brightYellow",
  "brightBlue", "brightMagenta", "brightCyan", "brightWhite",
] as const;

/** Validates the xterm palette of a theme payload; null (with a warning) if incomplete. */
export function toXtermTheme(payload: Record<string, string>): XtermTheme | null {
  const bad = XTERM_KEYS.filter((k) => typeof (payload as Record<string, unknown>)[k] !== "string");
  if (bad.length > 0) {
    console.warn(`ignoring xterm theme, bad keys: ${bad.join(", ")}`);
    return null;
  }
  return payload as unknown as XtermTheme;
}
