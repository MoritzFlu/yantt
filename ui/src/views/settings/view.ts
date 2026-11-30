import type { SettingEdit, SettingsFile, SettingsSnapshot, SettingsWritten, ThemeSummary } from "../../gen";
import { dispatch, onCoreEvent } from "../../ipc";
import { views, type View } from "../../registry";
import { getDockApi, openInCenter } from "../../shell/api";
import { setKeymap } from "../../shell/keys";
import { toast } from "../../shell/toast";
import { setThemeChoice } from "../../theme";
import { errorText } from "../../util/error";
import { h, type SettingsHost } from "./host";
import { SECTIONS, searchSettings, sectionLabel, type SectionId } from "./model";
import { settingRow } from "./rows";
import { RENDERERS } from "./sections";
import { loadSettings, loadThemes, saveSettings } from "./store";
import { openTextFile } from "../textfile";

export const SETTINGS_PANEL = "settings";

/** The open Settings view (it is a singleton tab). */
let current: SettingsView | null = null;

export class SettingsView implements View, SettingsHost {
  readonly id = "settings";
  readonly errors = new Map<string, string>();
  private snap: SettingsSnapshot | null = null;
  private themeList: ThemeSummary[] = [];
  private root: HTMLElement | null = null;
  private nav!: HTMLElement;
  private content!: HTMLElement;
  private bannerEl!: HTMLElement;
  private search!: HTMLInputElement;
  private section: SectionId = "general";
  private query = "";
  private updaters: Array<() => void> = [];
  private disposers: Array<() => void> = [];
  private offEvents: (() => void) | null = null;
  private reloading: Promise<void> | null = null;
  private disposed = false;

  mount(el: HTMLElement): void {
    current = this;
    const root = h("div", "y-settings");
    this.root = root;
    this.nav = h("nav", "y-settings-nav");
    this.nav.setAttribute("aria-label", "Settings sections");
    this.search = h("input", "y-set-input y-settings-search");
    this.search.type = "search";
    this.search.placeholder = "Search settings";
    this.search.setAttribute("aria-label", "Search settings");
    this.search.addEventListener("input", () => {
      this.query = this.search.value.trim();
      this.render();
    });
    const list = h("div", "y-settings-sections");
    for (const s of SECTIONS) {
      const b = h("button", "y-settings-navitem", s.label);
      b.type = "button";
      b.dataset.section = s.id;
      b.addEventListener("click", () => this.goto(s.id));
      list.append(b);
    }
    this.nav.append(this.search, list);
    const main = h("div", "y-settings-main");
    this.bannerEl = h("div", "y-settings-banner");
    this.bannerEl.hidden = true;
    this.bannerEl.setAttribute("role", "status");
    this.content = h("div", "y-settings-content");
    main.append(this.bannerEl, this.content);
    root.append(this.nav, main);
    el.append(root);
    this.offEvents = onCoreEvent((e) => {
      if (e.type === "configChanged") void this.reload();
    });
    void this.load();
  }

  private async load(): Promise<void> {
    try {
      [this.snap, this.themeList] = await Promise.all([loadSettings(), loadThemes()]);
    } catch (e) {
      this.content.textContent = `Settings could not be loaded: ${errorText(e)}`;
      return;
    }
    this.render();
  }

  /** Re-reads the snapshot and refreshes the controls (not the structure). */
  private reload(): Promise<void> {
    if (this.reloading) return this.reloading;
    this.reloading = (async () => {
      try {
        const next = await loadSettings();
        if (this.disposed) return;
        const changedOutside = this.snap !== null && next.files.some((f) => this.snap!.files.find((o) => o.file === f.file)?.hash !== f.hash);
        this.snap = next;
        if (changedOutside) for (const f of this.updaters) f();
      } catch {
        /* keep what is shown */
      }
    })().finally(() => {
      this.reloading = null;
    });
    return this.reloading;
  }

  // --- SettingsHost -----------------------------------------------------------

  snapshot(): SettingsSnapshot {
    if (!this.snap) throw new Error("settings not loaded");
    return this.snap;
  }

  themes(): ThemeSummary[] {
    return this.themeList;
  }

  onUpdate(f: () => void): void {
    this.updaters.push(f);
  }

  onDispose(f: () => void): void {
    this.disposers.push(f);
  }

  rerender(): void {
    this.render();
  }

  goto(section: SectionId): void {
    this.section = section;
    this.query = "";
    if (this.search) this.search.value = "";
    this.render();
  }

  openText(file: SettingsFile): void {
    openTextFile(file);
  }

  banner(message: string | null): void {
    this.bannerEl.textContent = message ?? "";
    this.bannerEl.hidden = message === null;
  }

  async clearThemeOverride(): Promise<void> {
    await dispatch({ type: "clearThemeOverride" });
    setThemeChoice({ overridden: false });
    await this.reload();
    for (const f of this.updaters) f();
    this.render();
  }

  async save(file: SettingsFile, edits: SettingEdit[]): Promise<SettingsWritten> {
    const hash = this.snapshot().files.find((f) => f.file === file)?.hash;
    const r = await saveSettings(file, edits, hash);
    for (const e of edits) if ("key" in e) this.errors.delete(e.key);
    if (r.stale) {
      this.banner(`${r.errors[0]?.message ?? "The file changed outside Settings; reloaded."}`);
      await this.reload();
      for (const f of this.updaters) f();
      return r;
    }
    if (!r.ok) {
      for (const e of r.errors) {
        if (e.key === "") this.banner(e.message);
        else this.errors.set(e.key, e.message);
      }
      for (const f of this.updaters) f();
      return r;
    }
    this.banner(null);
    await this.reload();
    if (file === "keymap") setKeymap(this.snapshot().binds);
    for (const f of this.updaters) f();
    return r;
  }

  // --- Rendering -------------------------------------------------------------

  private clearSection(): void {
    for (const d of this.disposers.splice(0)) d();
    this.updaters = [];
  }

  private render(): void {
    if (!this.snap) return;
    this.clearSection();
    for (const b of this.nav.querySelectorAll<HTMLElement>(".y-settings-navitem")) {
      const on = this.query === "" && b.dataset.section === this.section;
      b.classList.toggle("y-active", on);
      if (on) b.setAttribute("aria-current", "page");
      else b.removeAttribute("aria-current");
    }
    this.content.replaceChildren(this.query === "" ? RENDERERS[this.section](this) : this.results());
    this.content.scrollTop = 0;
  }

  private results(): HTMLElement {
    const root = h("div", "y-set-section y-set-results");
    const hits = searchSettings(this.query, this.snapshot().schema);
    root.append(h("h2", "y-set-title", hits.length === 0 ? `No settings match "${this.query}"` : `${hits.length} result${hits.length === 1 ? "" : "s"}`));
    for (const hit of hits) {
      if (hit.key) {
        const def = this.snapshot().schema.find((d) => d.key === hit.key)!;
        const wrap = h("div", "y-set-result");
        wrap.append(h("div", "y-set-resultsection", sectionLabel(hit.section)), settingRow(this, def));
        root.append(wrap);
      } else {
        const b = h("button", "y-set-resultlink");
        b.type = "button";
        b.append(h("span", "y-set-resultsection", sectionLabel(hit.section)), h("span", "", hit.label));
        b.addEventListener("click", () => this.goto(hit.section));
        root.append(b);
      }
    }
    return root;
  }

  state(): unknown {
    return null;
  }

  dispose(): void {
    this.disposed = true;
    this.clearSection();
    this.offEvents?.();
    this.root?.remove();
    if (current === this) current = null;
  }

  /** Test hook. */
  get currentSection(): SectionId {
    return this.section;
  }
}

export function registerSettingsView(): void {
  if (!views.get(SETTINGS_PANEL)) views.register(SETTINGS_PANEL, () => new SettingsView());
}

/** Opens the Settings tab (a singleton) and jumps to `section`. */
export function openSettings(section?: SectionId): void {
  const api = getDockApi();
  const existing = api?.getPanel(SETTINGS_PANEL);
  if (existing) existing.api.setActive();
  else openInCenter(SETTINGS_PANEL, SETTINGS_PANEL, "Settings", {});
  if (section) {
    // A view that is still being created takes the section when it has loaded.
    if (current) current.goto(section);
    else queueMicrotask(() => current?.goto(section));
  }
}

/** The palette command `Zotero: Test Connection`: the answer is a toast. */
export async function testZoteroFromPalette(): Promise<void> {
  try {
    const r = await dispatch({ type: "testZotero" });
    if (r.type === "connectionTest") toast(r.data.result.message, 6000);
  } catch (e) {
    toast(`Zotero test failed: ${errorText(e)}`, 6000);
  }
}
