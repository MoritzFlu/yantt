import type { ExportFormat, ExportTargets } from "../gen";
import { dispatch } from "../ipc";
import { activeEditor, allTracked } from "../editor/controllers";
import { commands } from "../registry";
import { openQuickInput, openTextInput, type Item } from "../shell/quickinput";
import { toast, toastError } from "../shell/toast";
import { errorText } from "../util/error";

const msg = errorText;

export function dirOf(path: string): string {
  const i = path.lastIndexOf("/");
  return i < 0 ? "" : path.slice(0, i);
}

const join = (dir: string, name: string): string => (dir === "" ? name : `${dir}/${name}`);

/** The target folders offered for a Pandoc export: each Overleaf repo with the export subfolder, then "other". */
export function targetItems(t: ExportTargets): Item[] {
  const items: Item[] = t.overleaf.map((r) => ({
    id: `ol:${r}`,
    label: join(r, t.subfolder),
    detail: "Overleaf repository (files are only written; push is a separate action)",
    data: join(r, t.subfolder),
  }));
  // The configured export folder inside the notes (D107).
  items.push({ id: "sub", label: t.subfolder, detail: "Configured export folder in the notes", data: t.subfolder });
  items.push({ id: "other", label: "Another folder in the notes…", data: null });
  return items;
}

const FORMATS: { id: ExportFormat; label: string; detail: string }[] = [
  { id: "tex", label: "LaTeX (.tex)", detail: "with references.bib and the linked images" },
  { id: "pdf", label: "PDF (.pdf)", detail: "needs a LaTeX engine for pandoc" },
  { id: "docx", label: "Word (.docx)", detail: "" },
];

/** Saves the note, so the export reads what the editor shows. */
async function flush(path: string): Promise<void> {
  await Promise.allSettled(allTracked().filter((t) => t.path === path).map((t) => t.saver.flush()));
}

async function pandoc(note: string, format: ExportFormat, targetDir: string): Promise<void> {
  try {
    await flush(note);
    const r = await dispatch({ type: "exportPandoc", data: { note, format, targetDir } });
    if (r.type === "jobStarted") toast(`Export to ${targetDir} started (see Jobs)`);
  } catch (e) {
    toastError(`The export could not be started: ${msg(e)}`);
  }
}

/** "Export: Pandoc…": format, then target folder. */
export async function exportPandoc(): Promise<void> {
  const ctl = activeEditor();
  if (!ctl) return toast("Open a note first");
  const note = ctl.path;
  let targets: ExportTargets = { overleaf: [], subfolder: "yantt" };
  try {
    const r = await dispatch({ type: "exportTargets" });
    if (r.type === "exportTargets") targets = r.data.targets;
  } catch {
    /* offer the plain folder only */
  }
  // Check pandoc before asking anything (ux4#19).
  if (targets.pandocMissing !== undefined) {
    return toastError(`pandoc was not found (${targets.pandocMissing})`, "Install it or set [export] pandoc in config.toml, then export again.");
  }
  openQuickInput({
    placeholder: "Export format",
    items: () => FORMATS.map((f) => ({ id: f.id, label: f.label, detail: f.detail, data: f.id })),
    onPick: (fmt) => {
      const format = fmt.data as ExportFormat;
      // The next box opens after this one closed.
      setTimeout(() => {
        openQuickInput({
          placeholder: "Target folder",
          items: () => targetItems(targets),
          onPick: (it) => {
            if (typeof it.data === "string") return void pandoc(note, format, it.data);
            openTextInput({ placeholder: "Folder in the notes, e.g. export", onSubmit: (dir) => void pandoc(note, format, dir.replace(/\/+$/, "")) });
          },
        });
      }, 0);
    },
  });
}

async function bib(scope: string, target: string): Promise<void> {
  try {
    const r = await dispatch({ type: "exportBib", data: { scope, target } });
    if (r.type !== "bibExported") return;
    const { path, written, missing } = r.data.result;
    toast(`${written} entries written to ${path}${missing.length ? `; unknown keys: ${missing.join(", ")}` : ""}`, missing.length ? 8000 : 4000);
  } catch (e) {
    toastError(`The .bib export failed: ${msg(e)}`);
  }
}

/** "Export: Bib for Note…" and "Export: Bib for Folder…". */
export function exportBib(folder: boolean): void {
  const ctl = activeEditor();
  if (!ctl) return void toast("Open a note first");
  const scope = folder ? dirOf(ctl.path) : ctl.path;
  if (folder && scope === "") return void toast("The note is in the top folder; use Export: Bib for Note");
  const initial = join(dirOf(ctl.path), "references.bib");
  openTextInput({
    placeholder: `Bib file for ${folder ? "folder " : "note "}${scope}: save as (path in the notes, ending in .bib)`,
    initial,
    onSubmit: (t) => void bib(scope, t),
  });
}

export function registerExportCommands(): void {
  if (!commands.has("export.pandoc")) commands.register("export.pandoc", { id: "export.pandoc", title: "Export: Pandoc…", run: exportPandoc });
  if (!commands.has("export.bibNote")) commands.register("export.bibNote", { id: "export.bibNote", title: "Export: Bib for Note…", run: () => exportBib(false) });
  if (!commands.has("export.bibFolder")) commands.register("export.bibFolder", { id: "export.bibFolder", title: "Export: Bib for Folder…", run: () => exportBib(true) });
}
