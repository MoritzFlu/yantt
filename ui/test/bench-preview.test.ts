// @vitest-environment jsdom
// Regression gate for the "< 16 ms keystroke on a 5k-line note" invariant.
// jsdom has no layout or paint, so this measures state update + decoration work only;
// the real number comes from scripts/gui/bench-typing.sh. The 100 ms bound is a
// generous jsdom factor (6x; jsdom p95 is 15-47 ms and noisy under parallel load); the actual percentiles are logged.
import { describe, expect, it } from "vitest";
import { ensureSyntaxTree } from "@codemirror/language";
import { createEditor } from "../src/editor/editor-view";
import { clearMathCache } from "../src/editor/preview/syntax/math";
import { percentiles } from "../src/metrics";
import { genNote } from "../../scripts/gui/gen-bench-note.mjs";
import type { DocMeta } from "../src/gen";

describe("typing benchmark (5k lines, live preview)", () => {
  it("p95 dispatch time per keystroke stays small", () => {
    clearMathCache();
    const text = genNote(5000);
    expect(text.split("\n").length).toBeGreaterThanOrEqual(5000);
    const host = document.body.appendChild(document.createElement("div"));
    const view = createEditor(host, text, { eol: "lf", bom: false } as unknown as DocMeta, () => {});
    try {
      ensureSyntaxTree(view.state, view.state.doc.length, 10000);
      const results: Record<string, ReturnType<typeof percentiles>> = {};
      for (const where of ["middle", "end"] as const) {
        let pos = where === "middle" ? view.state.doc.line(2500).from : view.state.doc.length;
        view.dispatch({ selection: { anchor: pos }, scrollIntoView: true });
        const lat: number[] = [];
        for (let i = 0; i < 200; i++) {
          const t0 = performance.now();
          view.dispatch({ changes: { from: pos, insert: "x" }, selection: { anchor: pos + 1 }, userEvent: "input.type" });
          lat.push(performance.now() - t0);
          pos++;
        }
        results[where] = percentiles(lat);
      }
      console.log("bench-preview (jsdom, ms):", JSON.stringify(results));
      for (const r of Object.values(results)) expect(r.p95).toBeLessThan(100);
    } finally {
      view.destroy();
      host.remove();
    }
  }, 60_000);
});
