import { describe, expect, it, vi } from "vitest";
import { statusItems } from "../src/registry";
import { refreshStatusBar, renderStatusBar } from "../src/shell/statusbar";

const mk = (id: string, side: "left" | "right", priority: number, onClick?: () => void) =>
  statusItems.register(id, { id, side, priority, render: (el) => (el.textContent = id), onClick });

describe("statusbar", () => {
  it("orders by side then priority and handles clicks", () => {
    const click = vi.fn();
    mk("a", "left", 1);
    mk("b", "left", 5, click);
    mk("c", "right", 2);
    mk("d", "right", 9);
    const el = document.createElement("div");
    renderStatusBar(el);
    const ids = (s: string) => [...el.querySelectorAll(`.y-status-${s} .y-status-item`)].map((e) => e.textContent);
    expect(ids("left")).toEqual(["b", "a"]);
    expect(ids("right")).toEqual(["d", "c"]);
    (el.querySelector('[data-id="b"]') as HTMLElement).click();
    expect(click).toHaveBeenCalledOnce();
    mk("e", "left", 10);
    refreshStatusBar();
    expect(ids("left")[0]).toBe("e");
  });
});
