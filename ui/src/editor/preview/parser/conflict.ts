import type { MarkdownConfig } from "@lezer/markdown";

const START = /^<{7}( |$)/;
const END = /^>{7}( |$)/;
const SEP = /^={7}( |$)/;

/**
 * A merge conflict block (`<<<<<<<` … `=======` … `>>>>>>>`, optionally with a `|||||||` base
 * section) is one raw `ConflictBlock` node without children: its marker lines and both sides
 * are not parsed as Markdown, so `=======` is not a setext heading underline. Only a complete
 * block counts (start, separator, end in this order); the block may interrupt a paragraph.
 */
export const ConflictExtension: MarkdownConfig = {
  defineNodes: [{ name: "ConflictBlock" }],
  parseBlock: [
    {
      name: "ConflictBlock",
      parse(cx, line) {
        if (!START.test(line.text)) return false;
        const input = (cx as unknown as { input: { length: number; read(from: number, to: number): string } }).input;
        const rest = input.read(cx.lineStart, input.length).split("\n");
        let sep = false;
        let end = -1;
        for (let i = 1; i < rest.length; i++) {
          const t = rest[i]!.replace(/\r$/, "");
          if (START.test(t)) return false;
          if (!sep && SEP.test(t)) sep = true;
          else if (sep && END.test(t)) {
            end = i;
            break;
          }
        }
        if (end < 0) return false;
        const from = cx.lineStart;
        let to = from;
        for (let i = 0; i <= end; i++) {
          to = cx.lineStart + line.text.length;
          if (i < end && !cx.nextLine()) break;
        }
        cx.addElement(cx.elt("ConflictBlock", from, to));
        cx.nextLine();
        return true;
      },
      endLeaf(_cx, line) {
        return START.test(line.text);
      },
      before: "HorizontalRule",
    },
  ],
};
