// @vitest-environment jsdom
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PlotBlockInfo } from "../src/gen";
import { emitCoreEvent } from "../src/ipc";
import { notePath } from "../src/editor/preview/note-path";
import { plotFeature, setPlotFetcher } from "../src/editor/preview/syntax/plots";

Range.prototype.getClientRects = () => [] as unknown as DOMRectList;
Range.prototype.getBoundingClientRect = () => new DOMRect();

const block = (state: PlotBlockInfo["state"]): PlotBlockInfo => ({ index: 0, line: 1, script: "plots/fig.py", out: "fig.png", state, message: null });

let view: EditorView;
let calls = 0;
let current: PlotBlockInfo["state"] = "fresh";

beforeEach(() => {
  vi.useFakeTimers();
  calls = 0;
  current = "fresh";
  setPlotFetcher(async () => {
    calls++;
    return [block(current)];
  });
  view = new EditorView({
    parent: document.body,
    state: EditorState.create({ doc: "<!-- plot: script=plots/fig.py out=fig.png -->\n", extensions: [notePath.of("results.md"), ...(plotFeature.extensions ?? [])] }),
  });
});
afterEach(() => {
  view.destroy();
  vi.useRealTimers();
});

const badge = (): string | undefined => view.dom.querySelector<HTMLElement>(".y-plot-badge")?.dataset.state;

describe("2.18 the stale badge follows the script on disk", () => {
  it("shows the state on open and turns stale when a file changed on disk, without any edit", async () => {
    await vi.advanceTimersByTimeAsync(10);
    expect(badge()).toBe("fresh");
    const n = calls;
    current = "stale"; // the script was edited on disk
    emitCoreEvent({ type: "dirChanged", data: { dir: "plots" } });
    await vi.advanceTimersByTimeAsync(400);
    expect(calls).toBe(n + 1);
    expect(badge()).toBe("stale");
  });

  it("a burst of directory events asks the core once", async () => {
    await vi.advanceTimersByTimeAsync(10);
    const n = calls;
    for (let i = 0; i < 5; i++) emitCoreEvent({ type: "dirChanged", data: { dir: null } });
    await vi.advanceTimersByTimeAsync(400);
    expect(calls).toBe(n + 1);
  });
});
