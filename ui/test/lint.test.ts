// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { EditorSelection } from "@codemirror/state";
import { EditorFixture, META } from "./support/editor-fixture";
import { createEditor } from "../src/editor/editor-view";
import { currentDiagnostics, diagnosticAtCursor, textToDoc } from "../src/editor/lint";
import { routeCoreEvent } from "../src/editor/controllers";
import type { DiagItem } from "../src/gen/DiagItem";
import type { DocMeta } from "../src/gen";

const fx = new EditorFixture();
afterEach(() => fx.disposeAll());

const item = (from: number, to: number, over: Partial<DiagItem> = {}): DiagItem => ({
  from,
  to,
  severity: "warning",
  source: "rule",
  rule: "dbl",
  message: "two spaces",
  fixes: [{ label: "Replace with “ ”", from, to, insert: " " }],
  ...over,
});

describe("lint diagnostics", () => {
  it("shows the findings of the current version and drops stale ones", () => {
    const c = fx.make({ text: "a  b\n" });
    routeCoreEvent({ type: "diagnostics", data: { doc: 1, version: 0, items: [item(1, 3)] } });
    expect(currentDiagnostics(c.view.state).map((d) => [d.from, d.to])).toEqual([[1, 3]]);
    // An edit bumps the version: the result of the earlier save is stale.
    c.view.dispatch({ changes: { from: 0, insert: "x" } });
    routeCoreEvent({ type: "diagnostics", data: { doc: 1, version: 0, items: [item(2, 4), item(0, 1)] } });
    expect(currentDiagnostics(c.view.state).length).toBe(1);
    routeCoreEvent({ type: "diagnostics", data: { doc: 1, version: c.saver.currentVersion, items: [item(2, 4), item(0, 1)] } });
    expect(currentDiagnostics(c.view.state).length).toBe(2);
  });

  it("an empty list clears the underlines; unknown documents are ignored", () => {
    const c = fx.make({ text: "a  b\n" });
    routeCoreEvent({ type: "diagnostics", data: { doc: 1, version: 0, items: [item(1, 3)] } });
    routeCoreEvent({ type: "diagnostics", data: { doc: 1, version: 0, items: [] } });
    expect(currentDiagnostics(c.view.state)).toEqual([]);
    routeCoreEvent({ type: "diagnostics", data: { doc: 99, version: 0, items: [item(1, 3)] } });
  });

  it("showing diagnostics is not an edit", () => {
    const c = fx.make({ text: "a  b\n" });
    const v = c.saver.currentVersion;
    routeCoreEvent({ type: "diagnostics", data: { doc: 1, version: v, items: [item(1, 3)] } });
    expect(c.saver.currentVersion).toBe(v);
    expect(c.saver.dirty).toBe(false);
  });

  it("applies a quick fix with the diagnostic's current range", () => {
    const c = fx.make({ text: "a  b\n" });
    routeCoreEvent({ type: "diagnostics", data: { doc: 1, version: 0, items: [item(1, 3)] } });
    c.view.dispatch({ changes: { from: 0, insert: "xyz" } }); // the range moves to 4..6
    c.view.dispatch({ selection: EditorSelection.cursor(5) });
    const d = diagnosticAtCursor(c.view.state)!;
    expect(d.actions?.length).toBe(1);
    const cur = currentDiagnostics(c.view.state)[0]!;
    d.actions![0]!.apply(c.view, cur.from, cur.to);
    expect(c.view.state.doc.toString()).toBe("xyza b\n");
  });
});

describe("offsets of CRLF documents", () => {
  it("maps saved-text offsets (CRLF counts 2) to document positions", () => {
    const crlf = { eol: "crlf", bom: false } as unknown as DocMeta;
    const v = createEditor(document.body.appendChild(document.createElement("div")), "ab\r\ncd  ef\r\nxx\r\n", crlf, () => {}, "n.md");
    expect(v.state.lineBreak).toBe("\r\n");
    // Saved text: "ab\r\ncd  ef\r\nxx\r\n"; the double space is at text 6..8, document 5..7.
    expect(v.state.sliceDoc().slice(6, 8)).toBe("  ");
    expect([textToDoc(v.state, 6), textToDoc(v.state, 8)]).toEqual([5, 7]);
    expect(textToDoc(v.state, 0)).toBe(0);
    // Inside a CRLF: clamped to the line end.
    expect(textToDoc(v.state, 3)).toBe(2);
    expect(textToDoc(v.state, 4)).toBe(3);
    expect(textToDoc(v.state, 1000)).toBe(v.state.doc.length);
    v.destroy();
  });

  it("is the identity for LF", () => {
    const v = createEditor(document.body.appendChild(document.createElement("div")), "a\nb\n", META as unknown as DocMeta, () => {}, "n.md");
    expect(textToDoc(v.state, 3)).toBe(3);
    v.destroy();
  });
});
