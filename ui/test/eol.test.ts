// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { EditorState } from "@codemirror/state";
import { separatorFor } from "../src/editor/editor-view";

const mk = (doc: string, sep: string) => EditorState.create({ doc, extensions: [EditorState.lineSeparator.of(sep)] });

describe("eol round trip", () => {
  it("separatorFor", () => {
    expect(["lf", "crlf", "cr", "mixed"].map((e) => separatorFor(e as never))).toEqual(["\n", "\r\n", "\r", "\n"]);
  });

  it("crlf", () => {
    const s = mk("a\r\nb\r\n", "\r\n");
    expect(s.sliceDoc()).toBe("a\r\nb\r\n");
    const t = s.update({ changes: { from: s.doc.line(2).from, insert: "X" } }).state;
    expect(t.sliceDoc()).toBe("a\r\nXb\r\n");
  });

  it("mixed keeps \\r as characters", () => {
    const orig = "a\r\nb\nc\r";
    const s = mk(orig, "\n");
    expect(s.sliceDoc()).toBe(orig);
    const l2 = s.doc.line(2);
    expect(l2.text).toBe("b");
    const t = s.update({ changes: { from: l2.from + 1, insert: "Z" } }).state;
    expect(t.sliceDoc()).toBe("a\r\nbZ\nc\r");
  });

  it("cr only", () => {
    const s = mk("a\rb\r", "\r");
    expect(s.sliceDoc()).toBe("a\rb\r");
    expect(s.doc.lines).toBe(3);
  });
});
