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

export function setXtermTheme(t: XtermTheme): void {
  currentXterm = t;
}

export function xtermTheme(): XtermTheme | null {
  return currentXterm;
}

export function prefersDark(): boolean {
  return window.matchMedia?.("(prefers-color-scheme: dark)").matches ?? true;
}
