import katex from "katex";
import { Decoration } from "@codemirror/view";
import { WidgetType } from "@codemirror/view";
import type { Range } from "@codemirror/state";
import type { BlockSyntax, Syntax } from "../../../registry";
import type { PreviewFeature } from "../feature";
import { children } from "../helpers";
import { errorText } from "../../../util/error";

interface Entry {
  html?: string;
  error?: string;
}

const CACHE_SIZE = 500;
const cache = new Map<string, Entry>();
let renders = 0;

/** Number of real KaTeX renders so far (cache misses); for tests. */
export function mathRenderCount(): number {
  return renders;
}

export function clearMathCache(): void {
  cache.clear();
}

function lookup(tex: string, display: boolean): Entry {
  const key = `${display ? 1 : 0}\0${tex}`;
  const hit = cache.get(key);
  if (hit) {
    cache.delete(key);
    cache.set(key, hit);
    return hit;
  }
  renders++;
  let entry: Entry;
  try {
    entry = {
      html: katex.renderToString(tex, {
        displayMode: display,
        throwOnError: true,
        trust: false,
        strict: "ignore",
        output: "htmlAndMathml",
      }),
    };
  } catch (e) {
    entry = { error: errorText(e) };
  }
  cache.set(key, entry);
  if (cache.size > CACHE_SIZE) cache.delete(cache.keys().next().value as string);
  return entry;
}

/** Renders TeX to a fresh element; malformed input yields an error element showing the source. */
export function renderMath(tex: string, display: boolean): HTMLElement {
  const el = document.createElement(display ? "div" : "span");
  el.className = display ? "y-math y-math-display" : "y-math y-math-inline";
  const entry = lookup(tex, display);
  if (entry.html !== undefined) {
    el.innerHTML = entry.html;
  } else {
    el.classList.add("y-math-error");
    el.title = entry.error ?? "invalid TeX";
    el.textContent = tex;
  }
  return el;
}

export class MathWidget extends WidgetType {
  constructor(
    readonly tex: string,
    readonly display: boolean,
  ) {
    super();
  }

  eq(other: MathWidget): boolean {
    return other.tex === this.tex && other.display === this.display;
  }

  toDOM(): HTMLElement {
    return renderMath(this.tex, this.display);
  }

  get estimatedHeight(): number {
    if (!this.display) return -1;
    return 20 + 28 * Math.max(1, this.tex.split("\n").length);
  }

  // Clicks reach the editor so the caret lands next to the widget and reveals the source.
  ignoreEvent(): boolean {
    return false;
  }
}

const inlineSrc = Decoration.mark({ class: "y-math-src" });

export const inlineMathSyntax: Syntax = {
  id: "inline-math",
  nodes: ["InlineMath"],
  decorate(n, ctx) {
    const out: Range<Decoration>[] = [];
    if (ctx.revealed(n.from, n.to)) {
      out.push(inlineSrc.range(n.from, n.to));
      return out;
    }
    const tex = ctx.state.sliceDoc(n.from + 1, n.to - 1);
    out.push(Decoration.replace({ widget: new MathWidget(tex, false) }).range(n.from, n.to));
    return out;
  },
};

const blockWidgets = new Map<string, MathWidget>();

const blockMath: BlockSyntax = {
  id: "block-math",
  node: "BlockMath",
  build(node, state) {
    if (children(node, "BlockMathMark").length < 2) return null; // unclosed: stays source
    const tex = state.sliceDoc(node.from + 2, node.to - 2).trim();
    let w = blockWidgets.get(tex);
    if (!w) {
      if (blockWidgets.size > CACHE_SIZE) blockWidgets.clear();
      w = new MathWidget(tex, true);
      blockWidgets.set(tex, w);
    }
    return w;
  },
};

/** `$…$` inline math and `$$…$$` display math (KaTeX). */
export const mathFeature: PreviewFeature = { syntaxes: [inlineMathSyntax], blocks: [blockMath] };
