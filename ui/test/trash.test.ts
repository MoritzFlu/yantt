// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ago, openTrash, type TrashDeps } from "../src/commands/trash";
import type { TrashItem } from "../src/gen";

const tick = () => new Promise((r) => setTimeout(r, 0));
const items = (): TrashItem[] => [
  { id: "200/inbox/b.md", path: "inbox/b.md", at: 200, isDir: false },
  { id: "100/archive", path: "archive", at: 100, isDir: true },
];
const deps = (over: Partial<TrashDeps> = {}): TrashDeps => ({ list: vi.fn(async () => items()), restore: vi.fn(async () => {}), purge: vi.fn(async () => {}), ...over });
const rows = () => [...document.querySelectorAll<HTMLElement>(".y-trash-row")];

beforeEach(() => {
  document.body.innerHTML = "";
});

describe("Notes: Open Trash", () => {
  it("lists the items with Restore and Delete permanently", async () => {
    await openTrash(deps());
    expect(rows().map((r) => r.querySelector(".y-trash-name")!.textContent)).toEqual(["inbox/b.md", "archive/"]);
    expect([...rows()[0]!.querySelectorAll("button")].map((b) => b.textContent)).toEqual(["Restore", "Delete permanently"]);
  });

  it("Restore puts the item back at its old path and drops the row", async () => {
    const d = deps();
    await openTrash(d);
    rows()[0]!.querySelector<HTMLButtonElement>(".y-trash-restore")!.click();
    await tick();
    expect(d.restore).toHaveBeenCalledWith(expect.objectContaining({ id: "200/inbox/b.md", path: "inbox/b.md" }));
    expect(rows().length).toBe(1);
  });

  it("Delete permanently asks once more before it deletes", async () => {
    const d = deps();
    await openTrash(d);
    const b = rows()[1]!.querySelector<HTMLButtonElement>(".y-trash-purge")!;
    b.click();
    expect(d.purge).not.toHaveBeenCalled();
    expect(b.textContent).toBe("Really delete?");
    b.click();
    await tick();
    expect(d.purge).toHaveBeenCalledTimes(1);
    expect(rows().length).toBe(1);
  });

  it("a restore that fails keeps the row and says why", async () => {
    const d = deps({ restore: vi.fn(async () => Promise.reject({ kind: "io", message: "a.md exists; restore cancelled" })) });
    await openTrash(d);
    rows()[0]!.querySelector<HTMLButtonElement>(".y-trash-restore")!.click();
    await tick();
    expect(rows().length).toBe(2);
    expect(document.querySelector(".y-toast-error")!.textContent).toContain("exists");
  });

  it("an empty trash says so", async () => {
    await openTrash(deps({ list: async () => [] }));
    expect(document.querySelector(".y-trash-empty")!.textContent).toContain("empty");
  });

  it("ago", () => {
    expect(ago(0, 30_000)).toBe("just now");
    expect(ago(0, 5 * 60_000)).toBe("5 min ago");
    expect(ago(0, 3 * 3600_000)).toBe("3 h ago");
  });
});
