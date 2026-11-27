// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from "vitest";
import { commands, runCommand } from "../src/registry";
import { registerLayoutCommands } from "../src/shell/layouts";
import type { Dock } from "../src/shell/dock";
import type { LayoutBackend, StoredLayout } from "../src/shell/persist";

const tick = () => new Promise((r) => setTimeout(r, 0));

function fakeDock(hidden: Record<string, boolean>) {
  const toggled: string[] = [];
  const applied: unknown[] = [];
  const snap: StoredLayout = { version: 1, dockview: { s: 1 }, hidden: { left: false, right: true, bottom: true } };
  const dock = {
    isHidden: (s: string) => hidden[s],
    toggle: (s: string) => {
      toggled.push(s);
      hidden[s] = !hidden[s];
    },
    apply: (l: unknown) => (applied.push(l), true),
    snapshot: () => snap,
  } as unknown as Dock;
  return { dock, toggled, applied, snap };
}

function backend(names: string[] = []) {
  const calls: unknown[][] = [];
  const be: LayoutBackend = {
    get: async () => ({ current: null, names }),
    save: async (n, l) => void calls.push(["save", n, l]),
    load: async (n) => (calls.push(["load", n]), { loaded: n }),
    remove: async (n) => void calls.push(["remove", n]),
  };
  return { be, calls };
}

const input = () => document.querySelector<HTMLInputElement>(".y-qi-input")!;
const key = (k: string) => input().dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true }));

beforeEach(() => {
  document.body.innerHTML = "";
  for (const c of commands.all()) (commands as unknown as { items: Map<string, unknown> }).items.delete(c.id);
});

describe("layout commands", () => {
  it("Write hides every side that is shown", async () => {
    const f = fakeDock({ left: false, right: true, bottom: false });
    registerLayoutCommands(f.dock, backend().be);
    await runCommand("layout.write");
    expect(f.toggled.sort()).toEqual(["bottom", "left"]);
  });
  it("Research shows every side that is hidden", async () => {
    const f = fakeDock({ left: true, right: true, bottom: false });
    registerLayoutCommands(f.dock, backend().be);
    await runCommand("layout.research");
    expect(f.toggled.sort()).toEqual(["left", "right"]);
  });
  it("Save As prompts for a name and saves the snapshot under it", async () => {
    const f = fakeDock({});
    const b = backend();
    registerLayoutCommands(f.dock, b.be);
    await runCommand("layout.saveAs");
    input().value = "  focus ";
    key("Enter");
    await tick();
    expect(b.calls).toEqual([["save", "focus", f.snap]]);
    expect(document.querySelector(".y-qi")).toBeNull();
  });
  it("Load fetches the picked layout and applies it", async () => {
    const f = fakeDock({});
    const b = backend(["a", "b"]);
    registerLayoutCommands(f.dock, b.be);
    await runCommand("layout.load");
    await tick();
    input().value = "b";
    input().dispatchEvent(new Event("input", { bubbles: true }));
    key("Enter");
    await tick();
    expect(b.calls).toEqual([["load", "b"]]);
    expect(f.applied).toEqual([{ loaded: "b" }]);
  });
  it("Delete removes the picked layout", async () => {
    const f = fakeDock({});
    const b = backend(["a"]);
    registerLayoutCommands(f.dock, b.be);
    await runCommand("layout.delete");
    await tick();
    key("Enter");
    await tick();
    expect(b.calls).toEqual([["remove", "a"]]);
  });
});
