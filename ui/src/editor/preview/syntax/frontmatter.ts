import { Decoration, type EditorView, WidgetType } from "@codemirror/view";
import type { EditorState, Range } from "@codemirror/state";
import type { BlockSyntax, Syntax } from "../../../registry";
import type { PreviewFeature } from "../feature";

/** The keys shown as chips, in this order. */
const SHOWN = ["type", "topics", "created"] as const;

export type FrontmatterValue = string | string[];

/**
 * Reads the simple subset of YAML the notes use: `key: scalar`, `key: [a, b]` and
 * `key:` followed by `- item` lines, with comments and blank lines. Returns null for
 * anything else (nested maps, block scalars, anchors, tags, multi-line scalars).
 */
export function parseFrontmatter(src: string): Map<string, FrontmatterValue> | null {
  const lines = src.split(/\r?\n/).slice(1, -1);
  const out = new Map<string, FrontmatterValue>();
  let list: string[] | null = null;
  for (const raw of lines) {
    if (raw.trim() === "" || /^\s*#/.test(raw)) continue;
    const item = /^\s*-\s+(.*)$/.exec(raw);
    if (item) {
      if (!list) return null;
      const v = scalar(item[1]!);
      if (v === null) return null;
      list.push(v);
      continue;
    }
    const kv = /^([A-Za-z_][\w-]*):(?:\s+(.*))?$/.exec(raw.trimEnd());
    if (!kv) return null;
    list = null;
    const rest = (kv[2] ?? "").trim();
    if (rest === "") {
      list = [];
      out.set(kv[1]!, list);
    } else if (rest.startsWith("[")) {
      if (!rest.endsWith("]")) return null;
      const inner = rest.slice(1, -1).trim();
      const items: string[] = [];
      for (const part of inner === "" ? [] : inner.split(",")) {
        const v = scalar(part.trim());
        if (v === null || v === "") return null;
        items.push(v);
      }
      out.set(kv[1]!, items);
    } else {
      const v = scalar(rest);
      if (v === null) return null;
      out.set(kv[1]!, v);
    }
  }
  return out;
}

function scalar(s: string): string | null {
  const t = s.replace(/\s+#.*$/, "").trim();
  if (/^[|>&*!{[]/.test(t)) return null;
  const q = /^(["'])(.*)\1$/.exec(t);
  if (q) return q[2]!;
  if (/^["']/.test(t)) return null;
  return t;
}

const text = (v: FrontmatterValue): string[] => (Array.isArray(v) ? v : v === "" ? [] : [v]);

/** The chip for the properties that have no chip of their own ("+1 field"). */
export const moreLabel = (n: number): string => `+${n} field${n === 1 ? "" : "s"}`;

export class FrontmatterWidget extends WidgetType {
  constructor(readonly src: string) {
    super();
  }

  eq(o: FrontmatterWidget): boolean {
    return o.src === this.src;
  }

  toDOM(view: EditorView): HTMLElement {
    const el = document.createElement("div");
    el.className = "y-frontmatter";
    // A click puts the caret in the block, which reveals the raw text.
    el.addEventListener("mousedown", (e) => {
      e.preventDefault();
      view.dispatch({ selection: { anchor: 1 }, scrollIntoView: true });
      view.focus();
    });
    const data = parseFrontmatter(this.src);
    if (!data) {
      el.classList.add("y-frontmatter-raw");
      el.textContent = this.src;
      return el;
    }
    const chip = (key: string, value: string, hover?: string): void => {
      const c = document.createElement("span");
      c.className = `y-fm-chip y-fm-${key}`;
      c.dataset.key = key;
      c.textContent = value;
      if (hover) c.title = hover;
      el.append(c);
    };
    for (const k of SHOWN) for (const v of text(data.get(k) ?? "")) chip(k, v);
    const others = [...data.keys()].filter((k) => !(SHOWN as readonly string[]).includes(k));
    if (others.length > 0) chip("more", moreLabel(others.length), others.map((k) => `${k}: ${text(data.get(k)!).join(", ")}`).join("\n"));
    if (!el.hasChildNodes()) chip("more", "frontmatter");
    return el;
  }

  // Clicks reach the editor so the caret lands next to the widget and reveals the source.
  ignoreEvent(): boolean {
    return false;
  }
}

/**
 * D9 with one exception: a bare caret at offset 0 (where a note opens) does not
 * reveal the block, or the chips would never show; clicking them or moving into the
 * block does.
 */
export function frontmatterRevealed(state: EditorState, from: number, to: number): boolean {
  const doc = state.doc;
  const a = doc.lineAt(from).from;
  const b = doc.lineAt(Math.min(to, doc.length)).to;
  return state.selection.ranges.some((r) => !(r.empty && r.from === 0) && r.from <= b && r.to >= a);
}

const block: BlockSyntax = {
  id: "frontmatter",
  node: "Frontmatter",
  revealed: frontmatterRevealed,
  build: (node, state) => new FrontmatterWidget(state.sliceDoc(node.from, node.to)),
};

const srcLine = Decoration.line({ class: "y-frontmatter-src" });

/** Revealed: the raw block, monospace and dim. */
const rawSyntax: Syntax = {
  id: "frontmatter-src",
  nodes: ["Frontmatter"],
  decorate(n, ctx) {
    if (!frontmatterRevealed(ctx.state, n.from, n.to)) return [];
    const out: Range<Decoration>[] = [];
    const doc = ctx.state.doc;
    for (let l = doc.lineAt(n.from).number; l <= doc.lineAt(n.to).number; l++) out.push(srcLine.range(doc.line(l).from));
    return out;
  },
};

/** A leading YAML block as dim chips (type, topics, created); the raw text when it is revealed. */
export const frontmatterFeature: PreviewFeature = { syntaxes: [rawSyntax], blocks: [block] };
