import { EditorView } from "@codemirror/view";
import { headingsOf } from "../views/outline";
import { controllerForPath } from "./controllers";

export interface At {
  /** Heading text (or slug) to jump to. */
  heading?: string;
  /** 1-based line to jump to. */
  line?: number;
}

type Opener = (path: string) => void;

let opener: Opener = (path) => {
  void import("../views/editor").then((m) => m.openNote(path));
};

/** Replaces how notes are opened (tests). */
export function setNoteOpenImpl(fn: Opener): () => void {
  const old = opener;
  opener = fn;
  return () => {
    opener = old;
  };
}

const slug = (s: string): string =>
  s
    .normalize("NFC")
    .toLowerCase()
    .replace(/[^\p{L}\p{N}]+/gu, "-")
    .replace(/^-+|-+$/g, "");

/** Start of the heading in `view` matching `wanted` (text or slug, case-insensitive), or null. */
export function findHeading(view: EditorView, wanted: string): number | null {
  const w = slug(wanted);
  if (w === "") return null;
  const hs = headingsOf(view.state, 200);
  const exact = hs.find((h) => h.text.trim().toLowerCase() === wanted.trim().toLowerCase());
  const h = exact ?? hs.find((x) => slug(x.text) === w);
  return h ? h.from : null;
}

/** Moves the cursor to the heading or line of `at` and centres it; false if the target does not exist. */
export function jumpTo(view: EditorView, at: At): boolean {
  let pos: number | null = null;
  if (at.heading) pos = findHeading(view, at.heading);
  if (pos === null && at.line !== undefined && at.line > 0) {
    pos = view.state.doc.line(Math.min(at.line, view.state.doc.lines)).from;
  }
  if (pos === null) return false;
  view.dispatch({ selection: { anchor: pos }, effects: EditorView.scrollIntoView(pos, { y: "center" }), userEvent: "select" });
  view.focus();
  return true;
}

const WAIT_STEP_MS = 50;
const WAIT_MAX_MS = 4000;

/** Opens `path` and, once its editor exists, jumps to `at`. */
export function openNoteAt(path: string, at?: At): void {
  opener(path);
  if (!at || (!at.heading && !at.line)) return;
  let waited = 0;
  const tryJump = (): void => {
    const c = controllerForPath(path);
    if (c) {
      jumpTo(c.view, at);
      return;
    }
    waited += WAIT_STEP_MS;
    if (waited < WAIT_MAX_MS) setTimeout(tryJump, WAIT_STEP_MS);
  };
  setTimeout(tryJump, 0);
}
