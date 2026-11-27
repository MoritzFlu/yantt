import { describe, expect, it } from "vitest";
import { percentiles } from "../src/metrics";

describe("percentiles", () => {
  it("computes p50, p95 and max", () => {
    const xs = Array.from({ length: 100 }, (_, i) => 100 - i);
    expect(percentiles(xs)).toEqual({ p50: 50, p95: 95, max: 100 });
  });
  it("handles empty and single", () => {
    expect(percentiles([])).toEqual({ p50: 0, p95: 0, max: 0 });
    expect(percentiles([3])).toEqual({ p50: 3, p95: 3, max: 3 });
  });
});
