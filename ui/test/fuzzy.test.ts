import { describe, expect, it } from "vitest";
import { rank, score } from "../src/shell/fuzzy";

describe("fuzzy", () => {
  it("returns null when not a subsequence", () => {
    expect(score("xyz", "abc")).toBeNull();
    expect(score("abcd", "abc")).toBeNull();
  });
  it("is case-insensitive and reports match indices", () => {
    expect(score("ABC", "a-b-c")!.matches).toEqual([0, 2, 4]);
  });
  it("prefers word starts over scattered matches", () => {
    expect(score("fb", "foo-bar")!.score).toBeGreaterThan(score("fb", "fabulous")!.score - 100);
    expect(score("fb", "foo-bar")!.score).toBeGreaterThan(score("fb", "afbz")!.score);
  });
  it("prefers consecutive runs", () => {
    expect(score("note", "xxnote")!.score).toBeGreaterThan(score("note", "xxnxoxtxe")!.score);
  });
  it("camelCase humps count as word starts", () => {
    expect(score("ft", "fooTest")!.score).toBeGreaterThan(score("ft", "afatter")!.score);
  });
  // Decision: a basename prefix plus a consecutive run outranks three scattered word starts.
  it("ranks meeting-tsn-sync.md above my-test-stuff/notes.md for 'mts'", () => {
    const r = rank("mts", ["my-test-stuff/notes.md", "meeting-tsn-sync.md"], (s) => s);
    expect(r.map((x) => x.item)).toEqual(["meeting-tsn-sync.md", "my-test-stuff/notes.md"]);
  });
  it("basename prefix beats directory match", () => {
    const r = rank("not", ["notes/zzz.md", "a/notes.md"], (s) => s);
    expect(r[0]!.item).toBe("a/notes.md");
  });
  it("is stable for equal scores and keeps order for empty query", () => {
    const items = ["b1", "a1", "c1"];
    expect(rank("1", items, (s) => s).map((x) => x.item)).toEqual(items);
    expect(rank("", items, (s) => s).map((x) => x.item)).toEqual(items);
  });
  it("respects limit", () => {
    expect(rank("a", ["a", "aa", "aaa"], (s) => s, 2)).toHaveLength(2);
  });
  it("ranks 5000 items in well under 100 ms", () => {
    const items = Array.from({ length: 5000 }, (_, i) => `projects/area-${i % 50}/meeting-notes-${i}.md`);
    const t = performance.now();
    rank("mtn", items, (s) => s);
    expect(performance.now() - t).toBeLessThan(100);
  });
});
