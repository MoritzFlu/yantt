// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ERROR_MS, toastAction, toastError } from "../src/shell/toast";

const toasts = () => [...document.querySelectorAll(".y-toast")];

beforeEach(() => {
  vi.useFakeTimers();
  document.body.innerHTML = "";
});
afterEach(() => vi.useRealTimers());

describe("toasts", () => {
  it("undo toasts coalesce: one at a time, the latest wins", () => {
    for (const n of ["one", "two", "three"]) toastAction(n, { label: "Undo", run: () => {} }, { ms: 8000 });
    expect(toasts().map((t) => t.querySelector(".y-toast-text")!.textContent)).toEqual(["three"]);
  });

  it("an actionable error toast is not replaced and stays", () => {
    toastAction("dup", { label: "Remove duplicate", run: () => {} }, { error: true });
    toastAction("a", { label: "Undo", run: () => {} }, { ms: 8000 });
    toastAction("b", { label: "Undo", run: () => {} }, { ms: 8000 });
    expect(toasts().length).toBe(2);
    vi.advanceTimersByTime(60_000);
    expect(toasts().length).toBe(1);
    expect(toasts()[0]!.textContent).toContain("dup");
  });

  it("an error toast can be dismissed and goes by itself after 10 s", () => {
    toastError("first");
    toastError("second");
    expect(toasts().length).toBe(2);
    toasts()[0]!.querySelector<HTMLButtonElement>(".y-toast-close")!.click();
    expect(toasts().length).toBe(1);
    vi.advanceTimersByTime(ERROR_MS - 1);
    expect(toasts().length).toBe(1);
    vi.advanceTimersByTime(2);
    expect(toasts().length).toBe(0);
  });
});
