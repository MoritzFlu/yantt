export type CssVars = ReadonlyArray<readonly [string, string]>;

const warned = new Set<string>();

/** Style elements in cascade order: theme, then settings, then the user's own CSS. */
const STYLE_ORDER = ["y-theme", "y-settings", "y-user-css"];

/**
 * Sets (or with `null` removes) the content of the style element `id`. The
 * element is created once and the known style elements are kept in
 * {@link STYLE_ORDER}, so user CSS always comes after the theme.
 */
export function setStyle(id: string, css: string | null, doc: Document = document): void {
  let el = doc.getElementById(id);
  if (css === null) {
    el?.remove();
    return;
  }
  if (!el) {
    el = doc.createElement("style");
    el.id = id;
  }
  el.textContent = css;
  for (const sid of STYLE_ORDER) {
    const e = sid === id ? el : doc.getElementById(sid);
    if (e) doc.head.appendChild(e);
  }
}

/**
 * Applies theme variables. Without `root` they go into a `:root` style element
 * (so that `user.css` can override them); with a `root` element they are set
 * as inline properties on it.
 */
export function applyTheme(vars: CssVars, root?: HTMLElement): void {
  const valid: Array<readonly [string, string]> = [];
  for (const [name, value] of vars) {
    if (!name.startsWith("--y-") && !name.startsWith("--dv-")) {
      if (!warned.has(name)) {
        warned.add(name);
        console.warn(`ignoring theme variable: ${name}`);
      }
      continue;
    }
    valid.push([name, value]);
  }
  if (root) {
    for (const [name, value] of valid) root.style.setProperty(name, value);
    return;
  }
  setStyle("y-theme", `:root{${valid.map(([n, v]) => `${n}:${v};`).join("")}}`);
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

const xtermListeners = new Set<(t: XtermTheme | null) => void>();

export function setXtermTheme(t: XtermTheme | null): void {
  currentXterm = t;
  for (const f of [...xtermListeners]) f(t);
}

/** Calls `f` whenever the terminal palette changes (live theme switch); returns the unsubscribe. */
export function onXtermTheme(f: (t: XtermTheme | null) => void): () => void {
  xtermListeners.add(f);
  return () => xtermListeners.delete(f);
}

export function xtermTheme(): XtermTheme | null {
  return currentXterm;
}

export function prefersDark(): boolean {
  return window.matchMedia?.("(prefers-color-scheme: dark)").matches ?? true;
}

/**
 * What chose the theme: `theme` of config.toml (the only persistent source) and the quick toggle
 * (a session override kept in the state file). Without either, Paper/Ink follow the system.
 */
export interface ThemeChoice {
  config: string | null;
  overridden: boolean;
}

export const themeChoice: ThemeChoice = { config: null, overridden: false };

const unpinnedListeners = new Set<() => void>();

/** Calls `f` when the theme goes from chosen to not chosen (the system appearance applies again). */
export function onThemeUnpinned(f: () => void): void {
  unpinnedListeners.add(f);
}

/** Updates what chose the theme; fires {@link onThemeUnpinned} listeners on the transition to unchosen. */
export function setThemeChoice(patch: Partial<ThemeChoice>): void {
  const was = isThemePinned();
  Object.assign(themeChoice, patch);
  if (was && !isThemePinned()) for (const f of [...unpinnedListeners]) f();
}

/** Whether a theme was chosen, so it no longer follows the system appearance. */
export function isThemePinned(c: ThemeChoice = themeChoice): boolean {
  return c.config !== null || c.overridden;
}

/** The default theme for the system appearance: Paper (light) or Ink (dark). */
export function defaultThemeId(dark: boolean = prefersDark()): string {
  return dark ? "ink" : "paper";
}

/** The theme the toggle switches to: the other half of the current pair. */
export function pairedThemeId(id: string, appearance: "light" | "dark"): string {
  switch (id) {
    case "paper":
      return "ink";
    case "ink":
      return "paper";
    case "catppuccin-latte":
      return "catppuccin-mocha";
    case "catppuccin-mocha":
      return "catppuccin-latte";
    default:
      return defaultThemeId(appearance === "light");
  }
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
