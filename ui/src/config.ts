import type { ConfigPayload, EditorSettings, ThemeSummary } from "./gen";
import { dispatch } from "./ipc";
import { syncUserCommands } from "./commands/user-commands";
import { commands } from "./registry";
import { setKeymap } from "./shell/keys";
import { toastError } from "./shell/toast";
import { setStyle } from "./theme";
import { openSettings, testZoteroFromPalette } from "./views/settings/view";
import { openTextFile } from "./views/textfile";
import type { SectionId } from "./views/settings/model";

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

/** Sets `data-corners` on the root element: "square" turns the rounded corners off (base.css). */
export function applyCorners(corners: string, doc: Document = document): void {
  if (corners === "square") doc.documentElement.dataset.corners = "square";
  else delete doc.documentElement.dataset.corners;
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
  /** `theme` of config.toml as last read (null: none chosen). */
  configTheme?(theme: string | null): void;
}

/** Applies a configuration pushed by the core. */
export function applyConfig(c: ConfigPayload, hooks: ConfigHooks): void {
  setKeymap(c.keymap);
  applyEditorSettings(c.editor);
  applyCorners(c.corners);
  applyUserCss(c.userCss);
  syncThemeCommands(c.themes, hooks.setTheme);
  hooks.configTheme?.(c.theme);
  syncUserCommands(c.commands);
}

/** Fetches and applies the configuration; warnings from this first load become a toast. */
export async function loadConfig(hooks: ConfigHooks): Promise<void> {
  const r = await dispatch({ type: "getConfig" });
  if (r.type !== "config") return;
  applyConfig(r.data.config, hooks);
  if (r.data.config.warnings.length > 0) toastError(`Config: ${r.data.config.warnings.join("; ")}`, "Fix the file and save it; the app reloads it on its own.");
}

/** Palette entries of the Settings view: each jumps to its section. */
export function registerPreferenceCommands(): void {
  const defs: Array<[string, string, SectionId]> = [
    ["preferences.settings", "Preferences: Open Settings", "general"],
    ["preferences.keymap", "Preferences: Keyboard Shortcuts", "keybindings"],
    ["preferences.appearance", "Preferences: Theme and Appearance", "appearance"],
    ["preferences.tasks", "Preferences: Task Statuses", "tasks"],
    ["preferences.zotero", "Preferences: Zotero", "zotero"],
  ];
  for (const [id, title, section] of defs) {
    if (commands.has(id)) continue;
    commands.register(id, {
      id,
      title,
      ...(id === "preferences.settings" ? { keybinding: "Ctrl+," } : {}),
      run: () => openSettings(id === "preferences.settings" ? undefined : section),
    });
  }
  if (!commands.has("preferences.userCss"))
    commands.register("preferences.userCss", { id: "preferences.userCss", title: "Preferences: Edit User CSS", run: () => openTextFile("userCss") });
  if (!commands.has("zotero.test"))
    commands.register("zotero.test", { id: "zotero.test", title: "Zotero: Test Connection", run: () => testZoteroFromPalette() });
}
