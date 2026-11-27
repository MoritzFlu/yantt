import type { MarkdownConfig } from "@lezer/markdown";

/** Same bound as the index's frontmatter budget. */
const MAX_BYTES = 64 * 1024;
const CLOSE = /^(---|\.\.\.)[ \t]*$/;

/**
 * Offset just after the last character of the closing line of a YAML frontmatter
 * block at the start of `text` (`---` first line, closed by `---` or `...`), or -1.
 */
export function frontmatterEnd(text: string): number {
  if (!/^---[ \t]*(\r?\n|$)/.test(text)) return -1;
  let pos = text.indexOf("\n") + 1;
  if (pos === 0) return -1;
  const enc = new TextEncoder();
  // UTF-8 bytes before `pos`, kept incrementally (the budget is in bytes like the index).
  let bytes = enc.encode(text.slice(0, pos)).length;
  while (pos < text.length && bytes <= MAX_BYTES) {
    const nl = text.indexOf("\n", pos);
    const end = nl < 0 ? text.length : nl;
    const line = text.slice(pos, end);
    if (CLOSE.test(line.replace(/\r$/, ""))) return bytes + enc.encode(line).length <= MAX_BYTES ? end : -1;
    if (nl < 0) break;
    bytes += enc.encode(text.slice(pos, nl + 1)).length;
    pos = nl + 1;
  }
  return -1;
}

/**
 * A YAML frontmatter block at the very start of the document is one `Frontmatter`
 * node without children, so `---` is not a rule or setext underline and the keys are
 * not parsed as Markdown. Registered before `HorizontalRule`.
 */
export const FrontmatterExtension: MarkdownConfig = {
  defineNodes: [{ name: "Frontmatter" }],
  parseBlock: [
    {
      name: "Frontmatter",
      parse(cx, line) {
        if (cx.lineStart !== 0 || line.pos !== 0) return false;
        // `BlockContext.input` is not in the typings; it is the parse's text input.
        const input = (cx as unknown as { input: { length: number; read(from: number, to: number): string } }).input;
        const end = frontmatterEnd(input.read(0, Math.min(input.length, MAX_BYTES + 8)));
        if (end < 0) return false;
        while (cx.lineStart + line.text.length < end) if (!cx.nextLine()) break;
        cx.addElement(cx.elt("Frontmatter", 0, end));
        cx.nextLine();
        return true;
      },
      before: "HorizontalRule",
    },
  ],
};
