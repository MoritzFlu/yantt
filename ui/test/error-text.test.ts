import { describe, expect, it } from "vitest";
import { errorText } from "../src/util/error";

describe("errorText", () => {
  it("formats Error, string, IPC objects and never gives [object Object]", () => {
    expect(errorText(new Error("boom"))).toBe("boom");
    expect(errorText("plain")).toBe("plain");
    expect(errorText({ kind: "notFound", message: "templates/daily.md not found" })).toBe("templates/daily.md not found");
    expect(errorText({ kind: "invalid" })).toBe("invalid");
    expect(errorText({ error: { message: "inner" } })).toBe("inner");
    expect(errorText({ code: 3 })).toBe('{"code":3}');
    expect(errorText({})).toBe("Unknown error");
    expect(errorText(undefined)).toBe("Unknown error");
    expect(errorText(42)).toBe("42");
    for (const v of [{}, { a: { b: 1 } }, [], null, new Error("")]) expect(errorText(v)).not.toContain("[object Object]");
  });
});
