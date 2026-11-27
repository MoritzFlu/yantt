import { Facet, type EditorState } from "@codemirror/state";

/** Vault-relative path of the note shown by an editor ("" when unknown, e.g. in tests). */
export const notePath = Facet.define<string, string>({ combine: (v) => v[0] ?? "" });

/** Directory of the note ("" for the vault root). */
export function noteDir(state: EditorState): string {
  const p = state.facet(notePath);
  const i = p.lastIndexOf("/");
  return i < 0 ? "" : p.slice(0, i);
}
