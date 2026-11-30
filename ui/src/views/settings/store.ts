import type { ContentHash, SettingEdit, SettingsFile, SettingsSnapshot, SettingsWritten, ThemeSummary } from "../../gen";
import { dispatch } from "../../ipc";

export async function loadSettings(): Promise<SettingsSnapshot> {
  const r = await dispatch({ type: "getSettings" });
  if (r.type !== "settings") throw new Error(`unexpected reply: ${r.type}`);
  return r.data.settings;
}

export async function loadThemes(): Promise<ThemeSummary[]> {
  const r = await dispatch({ type: "listThemes" });
  return r.type === "themes" ? r.data.themes : [];
}

/** Writes `edits` to `file`. Without `expect` the current hash of the file is fetched first. */
export async function saveSettings(file: SettingsFile, edits: SettingEdit[], expect?: ContentHash): Promise<SettingsWritten> {
  let hash = expect;
  if (hash === undefined) {
    const s = await loadSettings();
    hash = s.files.find((f) => f.file === file)?.hash;
    if (hash === undefined) throw new Error(`no such settings file: ${file}`);
  }
  const r = await dispatch({ type: "setSettings", data: { file, expect: hash, edits } });
  if (r.type !== "settingsWritten") throw new Error(`unexpected reply: ${r.type}`);
  return r.data.result;
}

/** The theme chosen from the palette or Settings: stored in config.toml only. */
export async function setConfigTheme(id: string): Promise<SettingsWritten> {
  return saveSettings("config", [{ type: "set", key: "theme", value: id }]);
}
