// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { syntaxTree } from "@codemirror/language";
import { EditorState } from "@codemirror/state";
import { MarkExtension } from "../src/editor/preview/parser/mark";

function names(doc: string): string[] {
  const s = EditorState.create({ doc, extensions: [markdown({ base: markdownLanguage, extensions: [MarkExtension] })] });
  const out: string[] = [];
  syntaxTree(s).iterate({ enter: (n) => void out.push(n.name) });
  return out;
}

describe("==mark==", () => {
  it("parses Mark and MarkMark", () => {
    const n = names("a ==hi== b");
    expect(n).toContain("Mark");
    expect(n.filter((x) => x === "MarkMark")).toHaveLength(2);
  });
  it("leaves unpaired and spaced delimiters alone", () => {
    expect(names("a == b == c")).not.toContain("Mark");
    expect(names("a ==b")).not.toContain("Mark");
    expect(names("a ===b=== c")).not.toContain("Mark");
  });
});
