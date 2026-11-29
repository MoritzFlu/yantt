import type { EditorState } from "@codemirror/state";
import type { EditorView } from "@codemirror/view";
import { syntaxTree } from "@codemirror/language";
import { parseImgTag, type ImageSpec } from "./images";

export type Align = "left" | "center" | "right";

/** What to change: `undefined` leaves an attribute alone, `null` removes it. */
export interface ImgChange {
  width?: string | null;
  align?: Align | null;
}

export interface Edit {
  from: number;
  to: number;
  insert: string;
}

/** Width steps, in percent of the text column. */
export const SNAPS = [25, 50, 75, 100] as const;

/**
 * The width attribute for a dragged width of `px` in a container `container` px wide:
 * the nearest of 25/50/75/100 % (Alt: the free pixel width). Null if the container has no width.
 */
export function snapWidth(px: number, container: number, free: boolean): string | null {
  if (free) return String(Math.min(9999, Math.max(16, Math.round(px))));
  if (container <= 0) return null;
  const pct = (px / container) * 100;
  let best: number = SNAPS[0];
  for (const s of SNAPS) if (Math.abs(s - pct) < Math.abs(best - pct)) best = s;
  return `${best}%`;
}

/** The snap step after `current` (a width attribute) in direction `dir`; null when there is none. */
export function stepWidth(current: string | null, dir: 1 | -1, container: number): string | null {
  let pct = 100;
  if (current !== null) {
    const m = /^(\d+)(px|%)?$/.exec(current);
    if (m) {
      if (m[2] === "%") pct = Number(m[1]);
      else if (container > 0) pct = (Number(m[1]) / container) * 100;
    }
  }
  // Next strictly greater / smaller step.
  const next = dir > 0 ? SNAPS.find((s) => s > pct + 0.5) : [...SNAPS].reverse().find((s) => s < pct - 0.5);
  return next === undefined ? null : `${next}%`;
}

interface Attr {
  name: string;
  /** Start of the attribute including the white space before it. */
  start: number;
  valFrom: number;
  valTo: number;
}

/**
 * Minimal edits (offsets relative to `src`) that apply `ch` to a strict `<img ...>` tag.
 * Only the value of an existing attribute is replaced (or the attribute removed); a new
 * attribute is inserted before the closing `>` / `/>`. Everything else, line breaks and
 * attribute order included, stays byte for byte.
 */
export function tagEdits(src: string, ch: ImgChange): Edit[] | null {
  if (!parseImgTag(src)) return null;
  const attrs: Attr[] = [];
  for (const m of src.matchAll(/\s+(src|width|align|alt)="([^"]*)"/g)) {
    const valFrom = m.index + m[0].length - m[2].length - 1;
    attrs.push({ name: m[1]!, start: m.index, valFrom, valTo: valFrom + m[2].length });
  }
  const close = /\s*\/?>$/.exec(src);
  if (!close) return null;
  const edits: Edit[] = [];
  let add = "";
  for (const [name, v] of [["width", ch.width], ["align", ch.align]] as const) {
    if (v === undefined) continue;
    const a = attrs.find((x) => x.name === name);
    if (v === null) {
      if (a) edits.push({ from: a.start, to: a.valTo + 1, insert: "" });
    } else if (a) {
      edits.push({ from: a.valFrom, to: a.valTo, insert: v });
    } else {
      add += ` ${name}="${v}"`;
    }
  }
  if (add) edits.push({ from: close.index, to: close.index, insert: add });
  return edits.sort((x, y) => x.from - y.from);
}

/**
 * Converts `![alt](url)` to `<img src alt width align>` (once; later edits are `tagEdits`).
 * Null when it cannot be done without losing information (a title, quotes or angle brackets in
 * the URL or alt text, a backslash escape).
 */
export function markdownToImg(src: string, ch: ImgChange): string | null {
  const m = /^!\[([^\]]*)\]\(\s*(<[^>]*>|[^\s()]*)\s*\)$/.exec(src);
  if (!m) return null;
  const alt = m[1]!;
  let url = m[2]!;
  if (url.startsWith("<")) url = url.slice(1, -1);
  if (!url || /["<>\\&]/.test(url + alt)) return null;
  let out = `<img src="${url}"`;
  if (alt) out += ` alt="${alt}"`;
  if (ch.width) out += ` width="${ch.width}"`;
  if (ch.align) out += ` align="${ch.align}"`;
  return out + ">";
}

export interface ImageAt {
  from: number;
  to: number;
  /** "tag" for an HTML `<img>`, "md" for `![]()`. */
  kind: "tag" | "md";
  spec: ImageSpec | null;
}

const IMG_NODES = new Set(["Image", "HTMLTag", "HTMLBlock"]);

/**
 * The image whose widget sits at `pos`: the one starting at `pos` on its line, or, for the
 * widget shown after a revealed source, the one ending at `pos`.
 */
export function imageAt(state: EditorState, pos: number): ImageAt | null {
  const line = state.doc.lineAt(pos);
  let found: ImageAt | null = null;
  const take = (name: string, from: number, to: number): void => {
    const text = state.sliceDoc(from, to);
    const trimmed = text.trimEnd();
    const to2 = from + trimmed.length;
    if (name === "Image") found = { from, to: to2, kind: "md", spec: null };
    else {
      const spec = parseImgTag(trimmed);
      if (spec) found = { from, to: to2, kind: "tag", spec };
    }
  };
  syntaxTree(state).iterate({
    from: Math.max(line.from, pos === line.from ? pos : pos - 1),
    to: line.to,
    enter(n) {
      if (found || !IMG_NODES.has(n.name)) return;
      if (n.from >= pos) take(n.name, n.from, n.to);
      else if (n.to === pos) take(n.name, n.from, n.to);
      return false;
    },
  });
  if (!found) {
    // Revealed widget after its source: the node ends at `pos`.
    syntaxTree(state).iterate({
      from: line.from,
      to: pos,
      enter(n) {
        if (found || !IMG_NODES.has(n.name)) return;
        if (n.to === pos || state.sliceDoc(n.to, pos).trim() === "") take(n.name, n.from, n.to);
        return false;
      },
    });
  }
  return found;
}

/** Edits (absolute offsets) that apply `ch` to the image `at`; null when the image cannot be edited. */
export function imageChangeEdits(state: EditorState, at: ImageAt, ch: ImgChange): Edit[] | null {
  const src = state.sliceDoc(at.from, at.to);
  if (at.kind === "tag") return tagEdits(src, ch)?.map((e) => ({ ...e, from: e.from + at.from, to: e.to + at.from })) ?? null;
  const tag = markdownToImg(src, ch);
  return tag === null ? null : [{ from: at.from, to: at.to, insert: tag }];
}

/** Applies `ch` to the image whose widget is at `pos`. Returns false (nothing changed) if it cannot be edited. */
export function applyImageChange(view: EditorView, pos: number, ch: ImgChange): boolean {
  const at = imageAt(view.state, pos);
  if (!at) return false;
  const edits = imageChangeEdits(view.state, at, ch);
  if (!edits || edits.length === 0) return false;
  view.dispatch({ changes: edits, userEvent: "input.image" });
  return true;
}
