import type { ConfigFileKind, ConfigPayload, EditorSettings, ThemeSummary } from "./gen";
import { appState } from "./app-state";
import { dispatch } from "./ipc";
import { syncUserCommands } from "./commands/user-commands";
import { commands } from "./registry";
import { setKeymap } from "./shell/keys";
import { toast, toastError } from "./shell/toast";
import { setStyle } from "./theme";
import { openNote } from "./views/editor";

/** Editor settings as CSS variables (read by base.css) in the `y-settings` style element. */
export function applyEditorSettings(e: EditorSettings, doc: Document = document): void {
  const size = Number(e.fontSize);
  const width = Number(e.lineWidthCh);
  setStyle("y-settings", `:root{--y-editor-font-size:${size}px;--y-editor-width:${width}ch;}`, doc);
}

/**
 * Puts `user.css` into the `y-user-css` style element, after the theme. An inline
 * style element is allowed by the CSP (`style-src 'self' 'unsafe-inline'`).
 */
export function applyUserCss(css: string | null, doc: Document = document): void {
  setStyle("y-user-css", css !== null && css.trim() !== "" ? css : null, doc);
}

const themeCommandIds = new Set<string>();

/** Makes the palette commands `theme.<id>` match the available themes. */
export function syncThemeCommands(themes: ReadonlyArray<ThemeSummary>, setTheme: (id: string) => void | Promise<void>): void {
  for (const id of themeCommandIds) commands.unregister(id);
  themeCommandIds.clear();
  for (const t of themes) {
    const id = `theme.${t.id}`;
    if (commands.has(id)) continue;
    commands.register(id, { id, title: `Theme: ${t.title}`, run: () => setTheme(t.id) });
    themeCommandIds.add(id);
  }
}

export interface ConfigHooks {
  setTheme(id: string): void | Promise<void>;
}

/** Applies a configuration pushed by the core. */
export function applyConfig(c: ConfigPayload, hooks: ConfigHooks): void {
  setKeymap(c.keymap);
  applyEditorSettings(c.editor);
  applyUserCss(c.userCss);
  syncThemeCommands(c.themes, hooks.setTheme);
  syncUserCommands(c.commands);
}

/** Fetches and applies the configuration; warnings from this first load become a toast. */
export async function loadConfig(hooks: ConfigHooks): Promise<void> {
  const r = await dispatch({ type: "getConfig" });
  if (r.type !== "config") return;
  applyConfig(r.data.config, hooks);
  if (r.data.config.warnings.length > 0) toastError(`Config: ${r.data.config.warnings.join("; ")}`, "Fix the file and save it; the app reloads it on its own.");
}

/**
 * Opens a configuration file. Editor tabs are vault-relative in M1, so only a file
 * inside the notes folder opens in a tab; otherwise the path is shown.
 */
export async function openConfigFile(which: ConfigFileKind): Promise<void> {
  const r = await dispatch({ type: "openConfigFile", data: { which } });
  if (r.type !== "path") return;
  const root = appState.vault;
  if (root && r.data.path.startsWith(`${root}/`)) openNote(r.data.path.slice(root.length + 1));
  else toast(`Edit this file in your own editor: ${r.data.path}`, 10000);
}

export function registerPreferenceCommands(): void {
  const defs: Array<[string, string, ConfigFileKind]> = [
    ["preferences.settings", "Preferences: Open Settings (config.toml)", "config"],
    ["preferences.keymap", "Preferences: Open Keyboard Shortcuts (keymap.toml)", "keymap"],
    ["preferences.userCss", "Preferences: Open User CSS", "userCss"],
  ];
  for (const [id, title, which] of defs) {
    if (commands.has(id)) continue;
    commands.register(id, {
      id,
      title,
      run: () =>
        openConfigFile(which).catch((e) => toastError(`Could not open the file: ${e instanceof Error ? e.message : String((e as { message?: unknown })?.message ?? e)}`)),
    });
  }
}
