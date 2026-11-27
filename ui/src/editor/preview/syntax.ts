import type { DelimiterType, MarkdownConfig } from "@lezer/markdown";
import { Tag } from "@lezer/highlight";
import { tags } from "@lezer/highlight";

/** Highlight tag of `==mark==` content. */
export const markTag = Tag.define("mark", tags.content);

const MarkDelim: DelimiterType = { resolve: "Mark", mark: "MarkMark" };

const PUNCT = /[!-/:-@[-`{-~¡-¿‐-‧‰-⁞]/;

/** `==highlight==` inline syntax (Mark / MarkMark nodes). */
export const MarkExtension: MarkdownConfig = {
  defineNodes: [
    { name: "Mark", style: { "Mark/...": markTag } },
    { name: "MarkMark", style: tags.processingInstruction },
  ],
  parseInline: [
    {
      name: "Mark",
      parse(cx, next, pos) {
        if (next !== 61 /* = */ || cx.char(pos + 1) !== 61 || cx.char(pos + 2) === 61 || cx.char(pos - 1) === 61) return -1;
        const before = cx.slice(pos - 1, pos);
        const after = cx.slice(pos + 2, pos + 3);
        const sBefore = /\s|^$/.test(before);
        const sAfter = /\s|^$/.test(after);
        const pBefore = PUNCT.test(before);
        const pAfter = PUNCT.test(after);
        return cx.addDelimiter(
          MarkDelim,
          pos,
          pos + 2,
          !sAfter && (!pAfter || sBefore || pBefore),
          !sBefore && (!pBefore || sAfter || pAfter),
        );
      },
      after: "Emphasis",
    },
  ],
};
