import { Decoration } from "@codemirror/view";
import type { Range } from "@codemirror/state";
import type { SyntaxNodeRef } from "@lezer/common";
import type { DecorateCtx, Syntax } from "../../registry";

/** Replace decoration without widget: hides markup, treated as atomic. */
export const hide = Decoration.replace({});

/** Hides each child `markName` of the node unless the node's lines are revealed. */
function hideMarks(node: SyntaxNodeRef, ctx: DecorateCtx, markName: string, out: Range<Decoration>[]): void {
  if (ctx.revealed(node.from, node.to)) return;
  for (let c = node.node.firstChild; c; c = c.nextSibling) {
    if (c.name === markName && c.to > c.from) out.push(hide.range(c.from, c.to));
  }
}

function markup(id: string, node: string, cls: string, markName: string): Syntax {
  const deco = Decoration.mark({ class: cls });
  return {
    id,
    nodes: [node],
    decorate(n, ctx) {
      const out: Range<Decoration>[] = [];
      if (n.to > n.from) out.push(deco.range(n.from, n.to));
      hideMarks(n, ctx, markName, out);
      return out;
    },
  };
}

const headingLines = [1, 2, 3, 4, 5, 6].map((i) => Decoration.line({ class: `y-h${i}` }));

export const headingSyntax: Syntax = {
  id: "heading",
  nodes: [1, 2, 3, 4, 5, 6].map((i) => `ATXHeading${i}`),
  decorate(n, ctx) {
    const level = Number(n.name.slice("ATXHeading".length));
    const line = ctx.state.doc.lineAt(n.from);
    const out: Range<Decoration>[] = [headingLines[level - 1].range(line.from)];
    if (ctx.revealed(n.from, n.to)) return out;
    const m = n.node.getChild("HeaderMark");
    if (m && m.to > m.from && m.from === line.from) {
      const space = ctx.state.sliceDoc(m.to, m.to + 1) === " " && m.to < line.to ? 1 : 0;
      out.push(hide.range(m.from, m.to + space));
    }
    return out;
  },
};

export const builtinSyntaxes: Syntax[] = [
  headingSyntax,
  markup("emphasis", "Emphasis", "y-em", "EmphasisMark"),
  markup("strong", "StrongEmphasis", "y-strong", "EmphasisMark"),
  markup("strikethrough", "Strikethrough", "y-strike", "StrikethroughMark"),
  markup("mark", "Mark", "y-mark", "MarkMark"),
  markup("inline-code", "InlineCode", "y-code", "CodeMark"),
];
