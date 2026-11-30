import { icon } from "./icons";
import { dispatch } from "../ipc";
import { errText } from "../views/lenses";
import { activeNotePath } from "../views/editor";
import { explorerSelectedFolder, revealInExplorer } from "../views/explorer";
import { openNoteAt } from "../editor/navigate";
import { invalidateNotes, listFacets } from "../notes/cache";
import { slugify } from "../util/slug";
import { createNameField, openFieldPopover, type NameField } from "./namefield";

export type NameCheck = { ok: true; name: string } | { ok: false; error: string };

/** Validates a note name typed by the user and appends `.md` when missing. */
export function validateNoteName(raw: string): NameCheck {
  const s = raw.trim();
  if (s === "") return { ok: false, error: "Enter a name" };
  if (/[/\\]/.test(s)) return { ok: false, error: "A name cannot contain / or \\" };
  if (s === ".." || s === "." || s.includes("..")) return { ok: false, error: "A name cannot contain .." };
  // eslint-disable-next-line no-control-regex
  if (/[\u0000-\u001f]/.test(s)) return { ok: false, error: "A name cannot contain control characters" };
  if (s.startsWith(".")) return { ok: false, error: "A name cannot start with a dot" };
  const name = /\.md$/i.test(s) ? s : `${s}.md`;
  if (name.length === 3) return { ok: false, error: "Enter a name" };
  return { ok: true, name };
}

/** Validates a folder name (no `.md` suffix is added). */
export function validateFolderName(raw: string): NameCheck {
  const s = raw.trim();
  if (s === "") return { ok: false, error: "Enter a name" };
  if (/[/\\]/.test(s)) return { ok: false, error: "A name cannot contain / or \\" };
  if (s.includes("..")) return { ok: false, error: "A name cannot contain .." };
  // eslint-disable-next-line no-control-regex
  if (/[\u0000-\u001f]/.test(s)) return { ok: false, error: "A name cannot contain control characters" };
  if (s.startsWith(".")) return { ok: false, error: "A name cannot start with a dot" };
  return { ok: true, name: s };
}

export interface FolderSources {
  activeNote(): string | null;
  explorerFolder(): string | null;
}

const defaultSources: FolderSources = { activeNote: activeNotePath, explorerFolder: explorerSelectedFolder };

/** The folder a new note goes to: the active note's folder, else the Explorer selection, else the root (null). */
export function currentFolder(src: FolderSources = defaultSources): string | null {
  const note = src.activeNote();
  if (note) {
    const i = note.lastIndexOf("/");
    return i < 0 ? null : note.slice(0, i);
  }
  return src.explorerFolder() || null;
}

export interface CreateDeps {
  /** Creates the note `path` with `title`; `folder` lets the caller prefill the topic. */
  create(path: string, title: string, folder: string | null): Promise<void>;
  open(path: string): void;
}

const norm = (s: string): string => s.toLowerCase().replace(/[^\p{L}\p{N}]+/gu, "");

export const defaultCreateDeps: CreateDeps = {
  async create(path, title, folder) {
    const r = await dispatch({ type: "createNote", data: { path, template: null, title } });
    if (r.type !== "created") throw new Error(`unexpected reply: ${r.type}`);
    // A folder named like a known topic gives the note that topic (best effort).
    const leaf = folder?.split("/").pop();
    if (!leaf) return;
    try {
      const f = await listFacets();
      const topic = f.topics.find((t) => norm(t.name) === norm(leaf));
      if (topic) await dispatch({ type: "setMeta", data: { path: r.data.path, expect: r.data.hash, key: "topics", value: [topic.name] } });
      invalidateNotes();
    } catch {
      /* the note exists; the topic is a convenience */
    }
  },
  open(path) {
    openNoteAt(path);
    revealInExplorer(path);
  },
};

/** Creates `<folder>/<slug>.md` titled as typed, and opens it. Returns an error message, or null on success. */
export async function createNoteIn(folder: string | null, raw: string, deps: CreateDeps = defaultCreateDeps): Promise<string | null> {
  const v = validateNoteName(raw);
  if (!v.ok) return v.error;
  const title = v.name.replace(/\.md$/i, "");
  const file = `${slugify(title)}.md`;
  const path = folder ? `${folder}/${file}` : file;
  try {
    await deps.create(path, title, folder);
  } catch (e) {
    const m = errText(e);
    if (/exists|conflict/i.test(m)) return `A note named ${file} already exists here`;
    if (/indexing|busy/i.test(m)) return "The index is still being built; try again in a moment";
    return m;
  }
  deps.open(path);
  return null;
}

function where(folder: string | null): string {
  return folder ? `New note in ${folder}` : "New note name";
}

/** An always-visible field (welcome panel). */
export function createNewNoteField(resolve: () => string | null = currentFolder, deps: CreateDeps = defaultCreateDeps): NameField {
  return createNameField({
    placeholder: "New note name, Enter to create",
    persistent: true,
    submit: (raw) => createNoteIn(resolve(), raw, deps),
  });
}

/** A floating field for `folder` (context menu "New Note Here", command). */
export function openNewNotePopover(folder: string | null, anchor?: DOMRect | { x: number; y: number }, deps: CreateDeps = defaultCreateDeps): () => void {
  return openFieldPopover({ placeholder: where(folder), submit: (raw) => createNoteIn(folder, raw, deps) }, anchor);
}

/** Tab-bar header action: a "+" button that turns into the name field. */
export function createNewNoteAction(visible: () => boolean): { element: HTMLElement; refresh(): void } {
  const element = document.createElement("div");
  element.className = "y-newnote-actions";
  const btn = document.createElement("button");
  btn.className = "y-newnote-btn";
  btn.type = "button";
  btn.innerHTML = icon("plus", 16);
  btn.title = "New note";
  btn.setAttribute("aria-label", "New note");
  element.append(btn);
  const close = (): void => {
    element.replaceChildren(btn);
  };
  const open = (): void => {
    const folder = currentFolder();
    const field = createNameField({
      placeholder: where(folder),
      submit: (raw) => createNoteIn(currentFolder(), raw),
      onClose: close,
    });
    element.replaceChildren(field.el);
    field.focus();
  };
  btn.addEventListener("click", open);
  const refresh = (): void => {
    element.hidden = !visible();
  };
  refresh();
  return { element, refresh };
}

/** The `note.new` command: opens the field of the active editor group, or a popover. */
export function runNewNote(): void {
  const btn = document.querySelector<HTMLElement>(".y-newnote-actions:not([hidden]) .y-newnote-btn");
  if (btn) btn.click();
  else openNewNotePopover(currentFolder());
}
