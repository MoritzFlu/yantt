import type { SettingEdit, SettingsFile, SettingsSnapshot, SettingsWritten, ThemeSummary } from "../../gen";
import type { SectionId } from "./model";

/** What the section renderers use of the Settings view. */
export interface SettingsHost {
  snapshot(): SettingsSnapshot;
  themes(): ThemeSummary[];
  /** Field errors of the last failed writes, by key (`""` is not stored: it goes to the banner). */
  errors: Map<string, string>;
  /** Writes `edits` to `file`; field errors land in `errors`. */
  save(file: SettingsFile, edits: SettingEdit[]): Promise<SettingsWritten>;
  /** Registers a function that refreshes a control from the snapshot after a reload. */
  onUpdate(f: () => void): void;
  /** Registers cleanup run when the section is replaced or the view is closed. */
  onDispose(f: () => void): void;
  /** Re-renders the whole section (structure changed). */
  rerender(): void;
  goto(section: SectionId): void;
  /** Opens a settings file in a plain-text tab. */
  openText(file: SettingsFile): void;
  banner(message: string | null): void;
  /** Drops the quick-toggle theme override of this session. */
  clearThemeOverride(): Promise<void>;
}

export function h<K extends keyof HTMLElementTagNameMap>(tag: K, cls?: string, text?: string): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

export function button(label: string, onClick: () => void, cls = "y-set-btn", title?: string): HTMLButtonElement {
  const b = h("button", cls, label);
  b.type = "button";
  if (title) b.title = title;
  b.addEventListener("click", onClick);
  return b;
}

export function sectionHead(title: string, blurb?: string): HTMLElement {
  const d = h("header", "y-set-head");
  d.append(h("h2", "y-set-title", title));
  if (blurb) d.append(h("p", "y-set-blurb", blurb));
  return d;
}
