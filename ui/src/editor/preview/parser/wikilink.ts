import type { MarkdownConfig } from "@lezer/markdown";
import { tags } from "@lezer/highlight";

const LBRACKET = 91;
const RBRACKET = 93;
const BAR = 124;
const NEWLINE = 10;
/** Same bound as the index's extractor. */
const MAX_INNER = 300;

/**
 * `[[target#heading|alias]]` (index rules: no `[`, `]` or newline inside, at most 300
 * characters). Nodes: WikiLink > WikiLinkMark, WikiLinkTarget (up to `|`),
 * WikiLinkAlias (after `|`), WikiLinkMark.
 */
export const WikiLinkExtension: MarkdownConfig = {
  defineNodes: [
    { name: "WikiLink" },
    { name: "WikiLinkMark", style: tags.processingInstruction },
    { name: "WikiLinkTarget" },
    { name: "WikiLinkAlias" },
  ],
  parseInline: [
    {
      name: "WikiLink",
      parse(cx, next, pos) {
        if (next !== LBRACKET || cx.char(pos + 1) !== LBRACKET) return -1;
        const start = pos + 2;
        const limit = Math.min(cx.end, start + MAX_INNER + 2);
        let bar = -1;
        let close = -1;
        for (let i = start; i < limit; i++) {
          const c = cx.char(i);
          if (c === RBRACKET && cx.char(i + 1) === RBRACKET) {
            close = i;
            break;
          }
          if (c === LBRACKET || c === RBRACKET || c === NEWLINE) return -1;
          if (c === BAR && bar < 0) bar = i;
        }
        if (close < 0 || close - start > MAX_INNER) return -1;
        const end = close + 2;
        const kids = [cx.elt("WikiLinkMark", pos, start)];
        const tEnd = bar < 0 ? close : bar;
        if (tEnd > start) kids.push(cx.elt("WikiLinkTarget", start, tEnd));
        if (bar >= 0 && close > bar + 1) kids.push(cx.elt("WikiLinkAlias", bar + 1, close));
        kids.push(cx.elt("WikiLinkMark", close, end));
        return cx.addElement(cx.elt("WikiLink", pos, end, kids));
      },
      before: "Link",
    },
  ],
};

export interface WikiParts {
  target: string;
  heading: string | null;
  alias: string | null;
}

/** Splits the inside of `[[…]]` like the index: `|` first (alias), then `#` (heading), all trimmed. */
export function parseWikiInner(inner: string): WikiParts {
  const bar = inner.indexOf("|");
  const left = bar < 0 ? inner : inner.slice(0, bar);
  const alias = bar < 0 ? null : inner.slice(bar + 1).trim();
  const hash = left.indexOf("#");
  return {
    target: (hash < 0 ? left : left.slice(0, hash)).trim(),
    heading: hash < 0 ? null : left.slice(hash + 1).trim(),
    alias,
  };
}
