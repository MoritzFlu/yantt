import { Decoration } from "@codemirror/view";
import type { Range } from "@codemirror/state";
import type { SyntaxNode } from "@lezer/common";
import type { Syntax } from "../../../registry";
import type { PreviewFeature } from "../feature";
import { hide } from "../helpers";

/** Colour names of D8; each maps to the theme role `text.NAME`. */
export const TEXT_COLOURS = ["red", "orange", "yellow", "green", "blue", "purple", "gray"] as const;
export type TextColour = (typeof TEXT_COLOURS)[number];

const OPEN = new RegExp(`^<span style="color:(${TEXT_COLOURS.join("|")})">$`);

/** Opening tag text for a colour. */
export const openTag = (c: TextColour): string => `<span style="color:${c}">`;
export const CLOSE_TAG = "</span>";

export function colourOfOpenTag(text: string): TextColour | null {
  const m = OPEN.exec(text);
  return m ? (m[1] as TextColour) : null;
}

const marks = new Map<string, Decoration>(TEXT_COLOURS.map((c) => [c, Decoration.mark({ class: `y-text-${c}` })]));

function nextTag(n: SyntaxNode): SyntaxNode | null {
  for (let s = n.nextSibling; s; s = s.nextSibling) if (s.name === "HTMLTag") return s;
  return null;
}
function prevTag(n: SyntaxNode): SyntaxNode | null {
  for (let s = n.prevSibling; s; s = s.prevSibling) if (s.name === "HTMLTag") return s;
  return null;
}

/**
 * Pairs a valid opening tag with the next HTMLTag sibling (which must be
 * `</span>`); unclosed, nested, cross-block and unknown-name spans stay raw.
 */
export const colourSyntax: Syntax = {
  id: "colour-span",
  nodes: ["HTMLTag"],
  decorate(n, ctx) {
    const text = ctx.state.sliceDoc(n.from, n.to);
    let open: SyntaxNode;
    let close: SyntaxNode;
    let colour: TextColour | null;
    if (text === CLOSE_TAG) {
      const p = prevTag(n.node);
      if (!p) return [];
      colour = colourOfOpenTag(ctx.state.sliceDoc(p.from, p.to));
      open = p;
      close = n.node;
    } else {
      colour = colourOfOpenTag(text);
      open = n.node;
      const q = nextTag(n.node);
      if (!q || ctx.state.sliceDoc(q.from, q.to) !== CLOSE_TAG) return [];
      close = q;
    }
    if (!colour) return [];
    const out: Range<Decoration>[] = [];
    const hidden = !ctx.revealed(open.from, close.to);
    // The colour mark is emitted once, from the opening tag.
    if (n.from === open.from && close.from > open.to) out.push(marks.get(colour)!.range(open.to, close.from));
    if (hidden) out.push(hide.range(n.from, n.to));
    return out;
  },
};

export const colourFeature: PreviewFeature = { syntaxes: [colourSyntax] };
