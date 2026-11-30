// @vitest-environment jsdom
import { describe, expect, it, vi } from "vitest";
import { createNoteIn, currentFolder, validateNoteName } from "../src/shell/newnote";

describe("validateNoteName", () => {
  it("appends .md and trims", () => {
    expect(validateNoteName("  Idea ")).toEqual({ ok: true, name: "Idea.md" });
    expect(validateNoteName("a.md")).toEqual({ ok: true, name: "a.md" });
    expect(validateNoteName("A.MD")).toEqual({ ok: true, name: "A.MD" });
  });
  it("rejects empty, slashes, .. and dot-leading", () => {
    for (const bad of ["", "   ", "a/b", "a\\b", "..", "a..b", ".hidden", ".md"]) expect(validateNoteName(bad).ok, bad).toBe(false);
  });
});

describe("currentFolder", () => {
  const src = (note: string | null, folder: string | null) => ({ activeNote: () => note, explorerFolder: () => folder });
  it("active note first", () => expect(currentFolder(src("a/b/n.md", "x"))).toBe("a/b"));
  it("a root note means the root, not the Explorer selection", () => expect(currentFolder(src("n.md", "x"))).toBeNull());
  it("else the Explorer selection", () => expect(currentFolder(src(null, "x"))).toBe("x"));
  it("else the root", () => expect(currentFolder(src(null, null))).toBeNull());
});

describe("createNoteIn", () => {
  it("creates in the folder and opens", async () => {
    const create = vi.fn(async () => {});
    const open = vi.fn();
    expect(await createNoteIn("a/b", "Idea", { create, open })).toBeNull();
    expect(create).toHaveBeenCalledWith("a/b/idea.md", "Idea", "a/b");
    expect(open).toHaveBeenCalledWith("a/b/idea.md");
    await createNoteIn(null, "x.md", { create, open });
    expect(create).toHaveBeenLastCalledWith("x.md", "x", null);
  });
  it("uses a slug file name and keeps the typed title", async () => {
    const create = vi.fn(async () => {});
    await createNoteIn("projects/tsn", "Talk with Anna about CQF", { create, open: vi.fn() });
    expect(create).toHaveBeenCalledWith("projects/tsn/talk-with-anna-about-cqf.md", "Talk with Anna about CQF", "projects/tsn");
  });
  it("collision gives an inline message and does not open", async () => {
    const open = vi.fn();
    const e = await createNoteIn("a", "n", { create: async () => Promise.reject({ kind: "io", message: "conflict: a/n.md exists" }), open });
    expect(e).toBe("A note named n.md already exists here");
    expect(open).not.toHaveBeenCalled();
  });
  it("invalid names never reach the core", async () => {
    const create = vi.fn();
    expect(await createNoteIn("a", "../x", { create, open: vi.fn() })).toMatch(/cannot contain/);
    expect(create).not.toHaveBeenCalled();
  });
});
