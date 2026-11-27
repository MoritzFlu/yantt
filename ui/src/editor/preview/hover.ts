import { syntaxTree } from "@codemirror/language";
import { type EditorView, hoverTooltip } from "@codemirror/view";
import { hovers } from "../../registry";

/** Renders the first registered hover whose node matches at `pos` (or an ancestor). */
export function hoverAt(view: EditorView, pos: number): { dom: HTMLElement; from: number; to: number } | null {
  for (let n: ReturnType<typeof syntaxTree>["topNode"] | null = syntaxTree(view.state).resolveInner(pos, 1); n; n = n.parent) {
    for (const h of hovers.all()) {
      if (!h.nodes.includes(n.name)) continue;
      const dom = h.render(n, view);
      if (dom) return { dom, from: n.from, to: n.to };
    }
  }
  return null;
}

export function hoverExtension() {
  return hoverTooltip((view, pos) => {
    const h = hoverAt(view, pos);
    return h ? { pos: h.from, end: h.to, above: true, create: () => ({ dom: h.dom }) } : null;
  });
}
