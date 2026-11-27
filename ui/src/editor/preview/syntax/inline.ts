import { Decoration } from "@codemirror/view";
import type { Range } from "@codemirror/state";
import type { Syntax } from "../../../registry";
import type { PreviewFeature } from "../feature";
import { hide, hideMarks } from "../helpers";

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

const inlineSyntaxes: Syntax[] = [
  headingSyntax,
  markup("emphasis", "Emphasis", "y-em", "EmphasisMark"),
  markup("strong", "StrongEmphasis", "y-strong", "EmphasisMark"),
  markup("strikethrough", "Strikethrough", "y-strike", "StrikethroughMark"),
  markup("mark", "Mark", "y-mark", "MarkMark"),
  markup("inline-code", "InlineCode", "y-code", "CodeMark"),
];

/** Headings and inline marks: emphasis, strong, strikethrough, `==mark==`, inline code. */
export const inlineFeature: PreviewFeature = { syntaxes: inlineSyntaxes };
