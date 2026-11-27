import { describe, expect, it } from "vitest";
import { parse, serialise } from "../src/shell/persist";

const hidden = { left: false, right: true, bottom: true };

describe("persist", () => {
  it("round trips", () => {
    const dv = { grid: [1, 2] };
    expect(parse(serialise(dv, hidden))).toEqual({ version: 1, dockview: dv, hidden });
  });
  it("rejects null, bad JSON, wrong version, missing hidden", () => {
    expect(parse(null)).toBeNull();
    expect(parse("{nope")).toBeNull();
    expect(parse(JSON.stringify({ version: 2, dockview: {}, hidden }))).toBeNull();
    expect(parse(JSON.stringify({ version: 1, dockview: {} }))).toBeNull();
    expect(parse(JSON.stringify({ version: 1, dockview: {}, hidden: { left: true } }))).toBeNull();
    expect(parse("42")).toBeNull();
  });
});
