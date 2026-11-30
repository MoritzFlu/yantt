// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
const ready = vi.fn();
vi.mock("../src/views/explorer", () => ({ setExplorerVaultReady: (r: boolean) => ready(r) }));
const toastFn = vi.fn();
vi.mock("../src/shell/toast", () => ({ toast: (m: string) => toastFn(m), toastError: (m: string, n?: string) => toastFn(n ? `${m}. ${n}` : m) }));

const order: string[] = [];
vi.mock("../src/views/editor", () => ({
  flushAll: vi.fn(async () => {
    order.push("flush");
  }),
  closeAllEditors: vi.fn(() => {
    order.push("close");
  }),
  unsavedNotes: vi.fn((): string[] => []),
}));

import { closeAllEditors, unsavedNotes } from "../src/views/editor";
import { chooseVault, showWelcome, type VaultDeps } from "../src/firstrun";
import { appState } from "../src/app-state";

function deps(over: Partial<VaultDeps> = {}): VaultDeps {
  return {
    pickFolder: vi.fn(async () => "/n"),
    openVault: vi.fn(async () => ({ root: "/n", created: [] })),
    ...over,
  };
}

beforeEach(() => {
  ready.mockClear();
  toastFn.mockClear();
  appState.vault = null;
  document.body.innerHTML = "";
});

describe("chooseVault", () => {
  it("does not open a second chooser while one is open", async () => {
    let release: (p: string | null) => void = () => {};
    const d = deps({ pickFolder: vi.fn(() => new Promise<string | null>((r) => (release = r))) });
    const first = chooseVault(d);
    expect(await chooseVault(d)).toBe(false);
    expect(d.pickFolder).toHaveBeenCalledTimes(1);
    release(null);
    expect(await first).toBe(false);
  });
  it("returns false on cancel", async () => {
    const d = deps({ pickFolder: vi.fn(async () => null) });
    expect(await chooseVault(d)).toBe(false);
    expect(d.openVault).not.toHaveBeenCalled();
  });
  it("sets vault on success", async () => {
    expect(await chooseVault(deps())).toBe(true);
    expect(appState.vault).toBe("/n");
    expect(ready).toHaveBeenCalledWith(true);
    expect(toastFn).toHaveBeenCalledWith("Notes folder opened");
  });
  it("flushes and closes editors before opening the vault", async () => {
    order.length = 0;
    const d = deps({
      openVault: vi.fn(async () => {
        order.push("open");
        return { root: "/n", created: [] };
      }),
    });
    await chooseVault(d);
    expect(order).toEqual(["flush", "open", "close"]);
  });
  it("keeps editors open when openVault fails", async () => {
    vi.mocked(closeAllEditors).mockClear();
    const d = deps({ openVault: vi.fn(async () => { throw new Error("boom"); }) });
    expect(await chooseVault(d)).toBe(false);
    expect(closeAllEditors).not.toHaveBeenCalled();
  });
  it("asks before switching with unsaved notes; cancel keeps everything", async () => {
    vi.mocked(unsavedNotes).mockReturnValueOnce(["a.md"]);
    const d = deps();
    const p = chooseVault(d);
    await new Promise((r) => setTimeout(r, 0));
    expect(document.body.textContent).toContain("a.md");
    [...document.querySelectorAll<HTMLButtonElement>(".y-modal-btn")].find((b) => b.textContent === "Cancel")!.click();
    expect(await p).toBe(false);
    expect(d.openVault).not.toHaveBeenCalled();
  });
  it("switches anyway when confirmed", async () => {
    vi.mocked(unsavedNotes).mockReturnValueOnce(["a.md"]);
    const d = deps();
    const p = chooseVault(d);
    await new Promise((r) => setTimeout(r, 0));
    document.querySelector<HTMLButtonElement>(".y-modal-btn-primary")!.click();
    expect(await p).toBe(true);
    expect(d.openVault).toHaveBeenCalled();
  });
  it("does not flush on cancel", async () => {
    order.length = 0;
    await chooseVault(deps({ pickFolder: async () => null }));
    expect(order).toEqual([]);
  });
  it("toasts on error", async () => {
    const d = deps({ openVault: vi.fn(async () => { throw new Error("boom"); }) });
    expect(await chooseVault(d)).toBe(false);
    expect(toastFn).toHaveBeenCalledWith(expect.stringContaining("Could not open the folder: boom"));
  });
});

describe("showWelcome", () => {
  const click = async (): Promise<void> => {
    document.querySelector<HTMLButtonElement>(".y-modal-btn-primary")!.click();
    await new Promise((r) => setTimeout(r, 0));
  };
  it("removes overlay after success", async () => {
    showWelcome(document.body, deps());
    await click();
    expect(document.querySelector(".y-modal-backdrop")).toBeNull();
  });
  it("stays on cancel", async () => {
    showWelcome(document.body, deps({ pickFolder: async () => null }));
    await click();
    expect(document.querySelector(".y-modal-backdrop")).not.toBeNull();
  });
});
