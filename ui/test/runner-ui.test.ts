// @vitest-environment jsdom
import { EditorState } from "@codemirror/state";
import { describe, expect, it, vi } from "vitest";
import type { JobInfo, PlotBlockInfo, PlotConfirm } from "../src/gen";

vi.mock("../src/ipc", () => ({ dispatch: vi.fn(async () => ({ type: "ok" })), onCoreEvent: () => () => undefined }));

import { jobItems } from "../src/commands/jobs";
import { blockAt, confirmBody } from "../src/commands/plots";
import { dirOf, targetItems } from "../src/commands/exports";
import { JobsStore } from "../src/jobs/store";
import { badgeDecorations } from "../src/editor/preview/syntax/plots";

const job = (id: number, state: JobInfo["state"], title = `job ${id}`): JobInfo => ({ id, kind: "plot", title, state, detail: null });

describe("jobs", () => {
  it("keeps active jobs first and drops old finished ones", () => {
    const s = new JobsStore();
    for (let i = 1; i <= 30; i++) s.apply(job(i, "done"));
    s.apply(job(31, "running"));
    s.apply(job(32, "queued"));
    expect(s.active().map((j) => j.id)).toEqual([31, 32]);
    expect(s.all().length).toBe(22);
    expect(s.all()[2]!.id).toBe(30);
    s.apply(job(31, "cancelled"));
    expect(s.active().map((j) => j.id)).toEqual([32]);
  });

  it("offers cancel only for unfinished jobs", () => {
    const items = jobItems([job(1, "running", "Plot a.png"), job(2, "failed")]);
    expect(items[0]).toMatchObject({ label: "Cancel: Plot a.png", disabled: false, data: 1 });
    expect(items[1]).toMatchObject({ disabled: true });
    expect(jobItems([])[0]).toMatchObject({ label: "No jobs", disabled: true });
  });
});

describe("plots", () => {
  const b = (index: number, line: number, state: PlotBlockInfo["state"] = "stale"): PlotBlockInfo => ({ index, line, script: "p.py", out: "p.png", state, message: null });

  it("picks the marker at or above the cursor", () => {
    const blocks = [b(0, 3), b(1, 10)];
    expect(blockAt(blocks, 2)?.index).toBe(0);
    expect(blockAt(blocks, 3)?.index).toBe(0);
    expect(blockAt(blocks, 12)?.index).toBe(1);
    expect(blockAt([], 1)).toBeUndefined();
  });

  it("places one badge widget above each marker line", () => {
    const state = EditorState.create({ doc: "a\n<!-- plot: script=p.py -->\n![x](assets/p.png)\n<!-- plot: script=q.py -->\n" });
    const set = badgeDecorations(state, [b(0, 2), b(1, 4, "fresh"), b(2, 99)], () => undefined);
    const at: number[] = [];
    set.between(0, state.doc.length, (from) => void at.push(from));
    expect(at).toEqual([2, state.doc.line(4).from]);
  });

  it("shows the script, the hashed files and what is not covered", () => {
    const c: PlotConfirm = {
      script: "plots/f.py",
      scriptText: "print(1)",
      files: [{ path: "plots/f.py", hash: "abc123abc123" }, { path: "plots/h.py", hash: "def456def456" }],
      hash: "0".repeat(64),
      python: "python3",
      notCovered: "Not covered: data files.",
    };
    const el = confirmBody(c);
    expect(el.querySelector("pre")?.textContent).toBe("print(1)");
    expect([...el.querySelectorAll("li")].map((l) => l.textContent)).toEqual(["abc123abc123  plots/f.py", "def456def456  plots/h.py"]);
    expect(el.textContent).toContain("Not covered: data files.");
    expect(el.textContent).toContain("no sandbox");
  });
});

describe("exports", () => {
  it("offers the export subfolder of each Overleaf repository", () => {
    const items = targetItems({ overleaf: ["overleaf/paper"], subfolder: "yantt" });
    expect(items.map((i) => i.data)).toEqual(["overleaf/paper/yantt", "yantt", null]);
    expect(dirOf("a/b/c.md")).toBe("a/b");
    expect(dirOf("c.md")).toBe("");
  });
});
