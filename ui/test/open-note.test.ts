// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";
import { createDockview } from "dockview-core/dist/dockview-core.js";
import type { IContentRenderer } from "dockview-core";
import { setDockApi } from "../src/shell/api";
import { registerController, unregisterController } from "../src/editor/controllers";
import type { EditorController } from "../src/editor/controller";
import { openNote } from "../src/views/editor";

vi.mock("../src/ipc", () => ({ dispatch: vi.fn(), onCoreEvent: () => () => {} }));

class RO { observe() {} unobserve() {} disconnect() {} }
(globalThis as { ResizeObserver?: unknown }).ResizeObserver ??= RO;

describe("openNote after a move", () => {
  beforeEach(() => {
    document.body.innerHTML = "";
  });
  it("activates the renamed panel instead of opening a second one", () => {
    const api = createDockview(document.body.appendChild(document.createElement("div")), {
      createComponent: (): IContentRenderer => ({ element: document.createElement("div"), init() {} }),
    });
    setDockApi(api);
    api.addPanel({ id: "editor:old.md", component: "x", title: "old" });
    api.addPanel({ id: "editor:other.md", component: "x", title: "o", position: { referencePanel: "editor:old.md", direction: "within" } });
    const ctl = { docId: 7, path: "new.md", panelId: "editor:old.md" } as unknown as EditorController;
    registerController(ctl);
    openNote("new.md");
    expect(api.panels.length).toBe(2);
    expect(api.activePanel?.id).toBe("editor:old.md");
    unregisterController(ctl);
    openNote("new.md");
    expect(api.panels.length).toBe(3);
  });
});
