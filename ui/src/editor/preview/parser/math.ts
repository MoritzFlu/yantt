import type { BlockContext, InlineContext, Line, MarkdownConfig } from "@lezer/markdown";
import { tags } from "@lezer/highlight";

const DOLLAR = 36;
const BACKSLASH = 92;
const BACKTICK = 96;

const isSpace = (c: number): boolean => c === 32 || c === 9 || c === 10 || c === 13 || c === -1;
const isDigit = (c: number): boolean => c >= 48 && c <= 57;

/** End (exclusive) of the code span opening at `pos` (a backtick run), or -1 if it never closes. */
function skipCodeSpan(cx: InlineContext, pos: number, end: number): number {
  let n = 0;
  while (pos + n < end && cx.char(pos + n) === BACKTICK) n++;
  for (let i = pos + n; i < end; i++) {
    if (cx.char(i) !== BACKTICK) continue;
    let m = 0;
    while (i + m < end && cx.char(i + m) === BACKTICK) m++;
    if (m === n) return i + m;
    i += m - 1;
  }
  return -1;
}

function parseInlineMath(cx: InlineContext, next: number, pos: number): number {
  if (next !== DOLLAR) return -1;
  // `$$` inside a paragraph is not inline math; Pandoc: no whitespace after the opening `$`.
  if (cx.char(pos - 1) === DOLLAR || cx.char(pos + 1) === DOLLAR || isSpace(cx.char(pos + 1))) return -1;
  const end = cx.end;
  for (let i = pos + 1; i < end; i++) {
    const c = cx.char(i);
    if (c === BACKSLASH) {
      i++;
    } else if (c === BACKTICK) {
      const e = skipCodeSpan(cx, i, end);
      if (e > 0) i = e - 1;
      else while (i + 1 < end && cx.char(i + 1) === BACKTICK) i++;
    } else if (c === DOLLAR) {
      // Closing `$`: not preceded by whitespace, not followed by a digit.
      if (isSpace(cx.char(i - 1)) || isDigit(cx.char(i + 1))) continue;
      return cx.addElement(
        cx.elt("InlineMath", pos, i + 1, [cx.elt("InlineMathMark", pos, pos + 1), cx.elt("InlineMathMark", i, i + 1)]),
      );
    }
  }
  return -1;
}

const startsDisplay = (line: Line): boolean =>
  line.next === DOLLAR && line.text.charCodeAt(line.pos + 1) === DOLLAR;

function parseBlockMath(cx: BlockContext, line: Line): boolean {
  if (!startsDisplay(line)) return false;
  const start = cx.lineStart + line.pos;
  const marks = [cx.elt("BlockMathMark", start, start + 2)];
  const first = line.text.slice(line.pos + 2).trimEnd();
  let end: number;
  if (first.length > 2 && first.endsWith("$$")) {
    end = cx.lineStart + line.pos + 2 + first.length;
    marks.push(cx.elt("BlockMathMark", end - 2, end));
    cx.nextLine();
  } else {
    // Multi-line: runs to a line ending in `$$`; an unclosed block stops at the next blank line.
    end = cx.lineStart + line.text.length;
    for (;;) {
      const last = cx.lineStart + line.text.length;
      if (!cx.nextLine()) {
        end = last;
        break;
      }
      if (line.next < 0) {
        end = last;
        break;
      }
      const t = line.text.trimEnd();
      if (t.endsWith("$$")) {
        end = cx.lineStart + t.length;
        marks.push(cx.elt("BlockMathMark", end - 2, end));
        cx.nextLine();
        break;
      }
    }
  }
  cx.addElement(cx.elt("BlockMath", start, end, marks));
  return true;
}

/** `$…$` (Pandoc rule) inline math and `$$…$$` display math. Nodes: InlineMath/BlockMath with *Mark children. */
export const MathExtension: MarkdownConfig = {
  defineNodes: [
    { name: "InlineMath", style: tags.monospace },
    { name: "InlineMathMark", style: tags.processingInstruction },
    { name: "BlockMath", block: true, style: tags.monospace },
    { name: "BlockMathMark", style: tags.processingInstruction },
  ],
  parseInline: [{ name: "InlineMath", parse: parseInlineMath, before: "Escape" }],
  parseBlock: [
    {
      name: "BlockMath",
      parse: parseBlockMath,
      endLeaf: (_cx, line) => startsDisplay(line),
      before: "SetextHeading",
    },
  ],
};
