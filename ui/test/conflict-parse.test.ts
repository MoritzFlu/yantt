// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { ensureSyntaxTree } from "@codemirror/language";
import { EditorState } from "@codemirror/state";
import { ConflictExtension } from "../src/editor/preview/parser/conflict";
import { FrontmatterExtension } from "../src/editor/preview/parser/frontmatter";

function names(doc: string): string[] {
  const s = EditorState.create({ doc, extensions: [markdown({ base: markdownLanguage, extensions: [FrontmatterExtension, ConflictExtension] })] });
  const out: string[] = [];
  ensureSyntaxTree(s, s.doc.length, 10_000)!.iterate({ enter: (n) => void out.push(n.name) });
  return out;
}

describe("conflict blocks in the markdown parser", () => {
  it("does not read the ======= line as a setext heading underline", () => {
    const n = names("# T\n\n<<<<<<< HEAD\nmine\n=======\ntheirs\n>>>>>>> origin/main\n\nafter\n");
    expect(n).not.toContain("SetextHeading2");
    expect(n).toContain("ConflictBlock");
    // The text after the block is parsed as usual.
    expect(n.filter((x) => x === "Paragraph")).toHaveLength(1);
  });
  it("also covers diff3 blocks and a block glued to a paragraph", () => {
    const n = names("para\n<<<<<<< HEAD\nm\n||||||| base\nb\n=======\nt\n>>>>>>> o\n");
    expect(n).not.toContain("SetextHeading1");
    expect(n).not.toContain("SetextHeading2");
    expect(n).toContain("ConflictBlock");
  });
  it("leaves an ordinary setext heading alone", () => {
    const n = names("Title\n=======\n\ntext\n");
    expect(n).toContain("SetextHeading1");
    expect(n).not.toContain("ConflictBlock");
  });
  it("needs a complete block", () => {
    expect(names("<<<<<<< x\nfoo\n")).not.toContain("ConflictBlock");
    expect(names("<<<<<<<< x\nfoo\n=======\n>>>>>>>> y\n")).not.toContain("ConflictBlock");
  });
});
