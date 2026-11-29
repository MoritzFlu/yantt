import type { BlockContext, LeafBlock, LeafBlockParser, MarkdownConfig } from "@lezer/markdown";

const LBRACKET = 91;
const RBRACKET = 93;
const COLON = 58;
const LPAREN = 40;
const NEWLINE = 10;
const TASK_START = /^\[[ xX]\][ \t]/;
const MAX_INNER = 300;

const isKeyStart = (c: number): boolean => (c >= 65 && c <= 90) || (c >= 97 && c <= 122);
const isKeyChar = (c: number): boolean => isKeyStart(c) || (c >= 48 && c <= 57) || c === 95 || c === 45;

/** True while the inline content of a task list item is parsed (the parser is synchronous). */
let inTaskItem = false;

/**
 * The GFM `Task` leaf parser again, only so the inline parse of its content can be told
 * from a plain paragraph (`@lezer/markdown` gives an inline parser no block context).
 * Same nodes as `TaskList`'s own, which it shadows.
 */
class TaskLeaf implements LeafBlockParser {
  nextLine(): boolean {
    return false;
  }
  finish(cx: BlockContext, leaf: LeafBlock): boolean {
    inTaskItem = true;
    try {
      cx.addLeafElement(leaf, cx.elt("Task", leaf.start, leaf.start + leaf.content.length, [cx.elt("TaskMarker", leaf.start, leaf.start + 3), ...cx.parser.parseInline(leaf.content.slice(3), leaf.start + 3)]));
    } finally {
      inTaskItem = false;
    }
    return true;
  }
}

/**
 * `[key:: value]`, a Dataview-style inline field (the task tracker's `[status:: done]`), as
 * one `InlineField` node. Without this the markdown parser reads it as a (shortcut) link and
 * the highlighter would style it as one. Keys are words, the value has no `[`, `]` or newline.
 * Only inside a task list item, and never when a `(` or
 * `[` follows the `]`: `[std::vector](url)` and `[a::b][ref]` stay links.
 */
export const InlineFieldExtension: MarkdownConfig = {
  defineNodes: [{ name: "InlineField" }],
  parseBlock: [
    {
      name: "TaskFieldScope",
      leaf: (cx, leaf) => (TASK_START.test(leaf.content) && cx.parentType().name === "ListItem" ? new TaskLeaf() : null),
      before: "TaskList",
    },
  ],
  parseInline: [
    {
      name: "InlineField",
      parse(cx, next, pos) {
        if (next !== LBRACKET || !isKeyStart(cx.char(pos + 1))) return -1;
        if (!inTaskItem) return -1;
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
  ],
};
