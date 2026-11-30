import type { MarkdownConfig } from "@lezer/markdown";

const LBRACKET = 91;
const RBRACKET = 93;
const COLON = 58;
const LPAREN = 40;
const NEWLINE = 10;
const SPACE = 32;
const MAX_INNER = 300;

const isKeyStart = (c: number): boolean => (c >= 65 && c <= 90) || (c >= 97 && c <= 122);
const isKeyChar = (c: number): boolean => isKeyStart(c) || (c >= 48 && c <= 57) || c === 95 || c === 45;

/**
 * `[key:: value]`, a Dataview-style inline field (the task tracker's `[status:: done]`), and the
 * bare `key:: value` at the start of a line, as one `InlineField` node. Without this the markdown
 * parser reads the bracketed form as a (shortcut) link and the highlighter would style it as one.
 * Keys are words, the value has no `[`, `]` or newline. Never when a `(` or `[` follows the `]`:
 * `[std::vector](url)` and `[a::b][ref]` stay links; the bare form needs a space after `::`
 * (`std::vector` is C++, not a field).
 */
export const InlineFieldExtension: MarkdownConfig = {
  defineNodes: [{ name: "InlineField" }],
  parseInline: [
    {
      name: "InlineField",
      parse(cx, next, pos) {
        if (next !== LBRACKET || !isKeyStart(cx.char(pos + 1))) return -1;
        let i = pos + 2;
        while (isKeyChar(cx.char(i))) i++;
        if (cx.char(i) !== COLON || cx.char(i + 1) !== COLON) return -1;
        const limit = Math.min(cx.end, i + MAX_INNER);
        for (let j = i + 2; j < limit; j++) {
          const c = cx.char(j);
          if (c === RBRACKET) {
            const after = cx.char(j + 1);
            if (after === LPAREN || after === LBRACKET) return -1;
            return cx.addElement(cx.elt("InlineField", pos, j + 1));
          }
          if (c === LBRACKET || c === NEWLINE) return -1;
        }
        return -1;
      },
      before: "Link",
    },
    {
      name: "BareField",
      parse(cx, next, pos) {
        if (!isKeyStart(next) || (pos !== cx.offset && cx.char(pos - 1) !== NEWLINE)) return -1;
        let i = pos + 1;
        while (isKeyChar(cx.char(i))) i++;
        if (cx.char(i) !== COLON || cx.char(i + 1) !== COLON || cx.char(i + 2) !== SPACE) return -1;
        const limit = Math.min(cx.end, i + MAX_INNER);
        let j = i + 3;
        while (j < limit && cx.char(j) !== NEWLINE) j++;
        while (j > i + 3 && cx.char(j - 1) === SPACE) j--;
        if (j <= i + 3) return -1;
        return cx.addElement(cx.elt("InlineField", pos, j));
      },
      before: "Link",
    },
  ],
};
