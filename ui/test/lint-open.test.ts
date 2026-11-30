// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { EditorFixture } from "./support/editor-fixture";
import { setInvoke } from "../src/ipc";
import { commands, runCommand } from "../src/registry";
import { registerLintCommands } from "../src/commands/lint";
import { registerController, setActiveController } from "../src/editor/controllers";

const fx = new EditorFixture();
afterEach(() => {
  fx.disposeAll();
});

describe("2.17 lint when a note opens", () => {
  it("requestLint sends the document, its version and its current text to the core", async () => {
    const sent: unknown[] = [];
    setInvoke(async (_c, args) => {
      sent.push((args as { cmd: unknown }).cmd);
      return { type: "ok" };
    });
    const c = fx.make({ docId: 5, text: "see e.g. here\n" });
    const lints = (): unknown[] => sent.filter((s) => (s as { type: string }).type === "lintDoc");
    c.requestLint();
    expect(lints()).toEqual([{ type: "lintDoc", data: { id: 5, version: 0, text: "see e.g. here\n" } }]);
    c.view.dispatch({ changes: { from: 0, insert: "x" } });
    c.requestLint();
    expect((lints()[1] as { data: { version: number; text: string } }).data).toMatchObject({ version: 1, text: "xsee e.g. here\n" });
  });

  it("findings that arrive for the opened version are shown; an older version is dropped", () => {
    const c = fx.make({ docId: 6, text: "see e.g. here\n" });
    const item = { from: 4, to: 8, severity: "warning", message: "no e.g.", source: "rule", code: null, fixes: [] };
    c.onDiagnostics(5, [item] as never);
    expect(c.view.dom.querySelector(".cm-lintRange")).toBeNull();
    c.onDiagnostics(0, [item] as never);
    expect(c.view.dom.querySelector(".cm-lintRange")).not.toBeNull();
  });

  it("'Lint: Show Problems' asks for a fresh lint first", () => {
    const sent: { type: string }[] = [];
    setInvoke(async (_c, args) => {
      sent.push((args as { cmd: { type: string } }).cmd);
      return { type: "ok" };
    });
    registerLintCommands();
    const c = fx.make({ docId: 8, text: "a\n" });
    registerController(c);
    setActiveController(c);
    expect(commands.has("lint.panel")).toBe(true);
    runCommand("lint.panel");
    expect(sent.some((s) => s.type === "lintDoc")).toBe(true);
  });

  it("Next/Previous Problem with no problems says so (ux1)", async () => {
    setInvoke(async () => ({ type: "ok" }));
    if (!commands.has("lint.next")) registerLintCommands();
    const c = fx.make({ docId: 9, text: "clean\n" });
    registerController(c);
    setActiveController(c);
    document.body.innerHTML = "";
    await runCommand("lint.next");
    await runCommand("lint.prev");
    expect([...document.querySelectorAll(".y-toast")].map((t) => t.textContent)).toEqual(["No problems in this note", "No problems in this note"]);
  });
});
