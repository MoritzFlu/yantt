import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { StreamLanguage, syntaxHighlighting } from "@codemirror/language";
import { css } from "@codemirror/legacy-modes/mode/css";
import { toml } from "@codemirror/legacy-modes/mode/toml";
import { EditorState, type Extension } from "@codemirror/state";
import { EditorView, drawSelection, highlightActiveLine, keymap, lineNumbers } from "@codemirror/view";
import type { ContentHash, SettingsFile } from "../gen";
import { dispatch } from "../ipc";
import { views, type View } from "../registry";
import { openInCenter } from "../shell/api";
import { previewHighlight } from "../editor/preview/theme";
import { findSupport } from "../editor/find";
import { errorText } from "../util/error";

const NAMES: Record<SettingsFile, string> = { config: "config.toml", keymap: "keymap.toml", notes: ".notes.toml", userCss: "user.css" };

/** Idle time after the last keystroke before the text is written. */
export const AUTOSAVE_MS = 1200;

const theme = EditorView.theme({
  "&": { height: "100%", backgroundColor: "var(--y-editor-bg)", color: "var(--y-editor-fg)" },
  ".cm-scroller": { fontFamily: '"JetBrains Mono", ui-monospace, monospace', fontSize: "13px", lineHeight: "1.55" },
  ".cm-content": { caretColor: "var(--y-editor-cursor)", padding: "8px 0" },
  ".cm-gutters": { backgroundColor: "var(--y-editor-bg)", color: "var(--y-editor-gutter)", border: "none" },
  ".cm-cursor": { borderLeftColor: "var(--y-editor-cursor)" },
  "&.cm-focused": { outline: "none" },
  ".cm-selectionBackground, &.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, .cm-content ::selection": { background: "var(--y-editor-selection)" },
  ".cm-activeLine": { backgroundColor: "var(--y-editor-line-hl)" },
});

/**
 * A settings file as plain text: TOML or CSS highlighting, line numbers, no Markdown, no
 * preview, no outline. Writes are validated by the core; the text stays when it is refused.
 */
export class TextFileView implements View {
  readonly id = "textfile";
  private view: EditorView | null = null;
  private root: HTMLElement | null = null;
  private status!: HTMLElement;
  private hash: ContentHash | null = null;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private dirty = false;
  private saving: Promise<void> | null = null;

  constructor(private readonly file: SettingsFile) {}

  mount(el: HTMLElement): void {
    const root = document.createElement("div");
    root.className = "y-textfile";
    root.dataset.file = this.file;
    const bar = document.createElement("div");
    bar.className = "y-textfile-bar";
    const name = document.createElement("span");
    name.className = "y-textfile-name";
    name.textContent = NAMES[this.file];
    this.status = document.createElement("span");
    this.status.className = "y-textfile-status";
    this.status.setAttribute("role", "status");
    const save = document.createElement("button");
    save.type = "button";
    save.className = "y-set-btn";
    save.textContent = "Save";
    save.addEventListener("click", () => void this.save());
    const reload = document.createElement("button");
    reload.type = "button";
    reload.className = "y-set-btn";
    reload.textContent = "Reload from disk";
    reload.addEventListener("click", () => void this.load());
    bar.append(name, this.status, save, reload);
    const host = document.createElement("div");
    host.className = "y-textfile-editor";
    root.append(bar, host);
    el.append(root);
    this.root = root;
    void this.load(host);
  }

  private extensions(): Extension[] {
    return [
      lineNumbers(),
      history(),
      drawSelection(),
      highlightActiveLine(),
      keymap.of([{ key: "Mod-s", run: () => (void this.save(), true) }, ...defaultKeymap, ...historyKeymap, indentWithTab]),
      findSupport(),
      StreamLanguage.define(this.file === "userCss" ? css : toml),
      syntaxHighlighting(previewHighlight),
      EditorView.updateListener.of((u) => {
        if (!u.docChanged) return;
        this.dirty = true;
        this.setStatus("Unsaved changes");
        if (this.timer) clearTimeout(this.timer);
        this.timer = setTimeout(() => void this.save(), AUTOSAVE_MS);
      }),
      theme,
    ];
  }

  private setStatus(text: string, error = false): void {
    this.status.textContent = text;
    this.status.classList.toggle("y-set-error", error);
  }

  private async load(host?: HTMLElement): Promise<void> {
    try {
      const r = await dispatch({ type: "readConfigText", data: { file: this.file } });
      if (r.type !== "configText") throw new Error(`unexpected reply: ${r.type}`);
      this.hash = r.data.hash;
      const parent = host ?? this.view?.dom.parentElement;
      if (!parent) return;
      this.view?.destroy();
      this.view = new EditorView({ state: EditorState.create({ doc: r.data.text, extensions: this.extensions() }), parent });
      this.dirty = false;
      this.root?.setAttribute("data-path", r.data.path);
      this.setStatus(r.data.exists ? r.data.path : `${r.data.path} (not created yet; saving creates it)`);
    } catch (e) {
      this.setStatus(`Cannot read the file: ${errorText(e)}`, true);
    }
  }

  /** Writes the text; a refused write keeps the text and shows the reason. */
  save(): Promise<void> {
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
    const text = this.view?.state.doc.toString() ?? "";
    const run = async (): Promise<void> => {
      if (!this.hash || !this.dirty) return;
      try {
        const r = await dispatch({ type: "writeConfigText", data: { file: this.file, expect: this.hash, text } });
        if (r.type !== "settingsWritten") throw new Error(`unexpected reply: ${r.type}`);
        const w = r.data.result;
        if (w.ok) {
          this.hash = w.hash ?? this.hash;
          this.dirty = (this.view?.state.doc.toString() ?? text) !== text;
          this.setStatus(this.dirty ? "Unsaved changes" : "Saved");
        } else if (w.stale) {
          this.setStatus("The file changed outside this editor. Reload it to continue; your text stays until then.", true);
          if (w.hash) this.hash = null;
        } else this.setStatus(w.errors[0]?.message ?? "The file was not saved", true);
      } catch (e) {
        this.setStatus(errorText(e), true);
      }
    };
    this.saving = (this.saving ?? Promise.resolve()).then(run);
    return this.saving;
  }

  state(): unknown {
    return null;
  }

  dispose(): void {
    if (this.timer) clearTimeout(this.timer);
    // Unsaved text is written once on the way out (a refused write is dropped silently).
    if (this.dirty) void this.save();
    this.view?.destroy();
    this.view = null;
    this.root?.remove();
  }
}

export function registerTextFileView(): void {
  if (!views.get("textfile")) {
    views.register("textfile", (p) => new TextFileView(((p as { file?: SettingsFile } | undefined)?.file ?? "config") as SettingsFile));
  }
}

/** Opens a settings file in a plain-text tab (one tab per file). */
export function openTextFile(file: SettingsFile): void {
  openInCenter(`textfile:${file}`, "textfile", NAMES[file], { file });
}
