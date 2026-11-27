import { Decoration } from "@codemirror/view";
import type { Range } from "@codemirror/state";
import type { SyntaxNode, SyntaxNodeRef } from "@lezer/common";
import type { DecorateCtx } from "../../registry";

/** Replace decoration without widget: hides markup, treated as atomic. */
export const hide = Decoration.replace({});

/** Direct children of `node` named `name`. */
export function children(node: SyntaxNodeRef, name: string): SyntaxNode[] {
  return node.node.getChildren(name);
}

/** Hides each child `markName` of the node unless the node's lines are revealed. */
export function hideMarks(node: SyntaxNodeRef, ctx: DecorateCtx, markName: string, out: Range<Decoration>[]): void {
  if (ctx.revealed(node.from, node.to)) return;
  for (const c of children(node, markName)) if (c.to > c.from) out.push(hide.range(c.from, c.to));
}
