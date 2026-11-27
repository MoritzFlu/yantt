import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setInvoke, emitCoreEvent } from "../src/ipc";
import { cachedNotes, invalidateNotes, linkKey, listFacets, listNotes, onNotesChange, resetNotesCache, resolveWikiTarget } from "../src/notes/cache";
import type { NoteSummary } from "../src/gen";

const N = (path: string, title = path, extra: Partial<NoteSummary> = {}): NoteSummary => ({ path, title, type: null, topics: [], mtime: 0, hash: "h", ...extra }) as NoteSummary;

let replies: unknown[];
const invoke = vi.fn(async (_c: string, a?: Record<string, unknown>) => {
  const cmd = a!.cmd as { type: string };
  void cmd;
  return replies.shift();
});

beforeEach(() => {
  resetNotesCache();
  invoke.mockClear();
  setInvoke(invoke);
});
afterEach(() => resetNotesCache());

describe("notes cache", () => {
  it("fetches once per generation and refetches after indexChanged", async () => {
    replies = [
      { type: "notes", data: { notes: [N("a.md")], indexing: false } },
      { type: "notes", data: { notes: [N("a.md"), N("b.md")], indexing: false } },
    ];
    expect((await listNotes()).notes).toHaveLength(1);
    await listNotes();
    expect(invoke).toHaveBeenCalledTimes(1);
    const changed = vi.fn();
    onNotesChange(changed);
    emitCoreEvent({ type: "indexChanged", data: { generation: 2 } });
    expect(changed).toHaveBeenCalled();
    expect((await listNotes()).notes).toHaveLength(2);
    expect(cachedNotes()).toHaveLength(2);
  });

  it("does not cache an indexing reply", async () => {
    replies = [
      { type: "notes", data: { notes: [], indexing: true } },
      { type: "notes", data: { notes: [N("a.md")], indexing: false } },
    ];
    expect((await listNotes()).indexing).toBe(true);
    expect(cachedNotes()).toBeNull();
    expect((await listNotes()).indexing).toBe(false);
  });

  it("caches facets and invalidates them too", async () => {
    replies = [
      { type: "facets", data: { types: [], topics: [{ name: "x", count: 1 }], inbox: 0, indexing: false } },
      { type: "facets", data: { types: [], topics: [], inbox: 0, indexing: false } },
    ];
    expect((await listFacets()).topics).toHaveLength(1);
    await listFacets();
    expect(invoke).toHaveBeenCalledTimes(1);
    invalidateNotes();
    expect((await listFacets()).topics).toHaveLength(0);
  });
});

describe("resolveWikiTarget (D19)", () => {
  const list = [
    N("deep/dir/Meeting TSN.md", "TSN Sync"),
    N("Meeting TSN.md", "Other"),
    N("ärger.md", "Ärger"),
    N("x/y/note.md", "Note"),
    N("z/note.md", "Note 2"),
    N("ebpf-notes.md", "eBPF"),
    N("My_Other-Note.md", "Mine"),
  ];

  it("treats space, hyphen and underscore as equal (D27)", () => {
    expect(resolveWikiTarget(list, "Ebpf Notes")!.note.path).toBe("ebpf-notes.md");
    expect(resolveWikiTarget(list, "ebpf_notes.md")!.note.path).toBe("ebpf-notes.md");
    expect(resolveWikiTarget(list, "my other note")!.note.path).toBe("My_Other-Note.md");
    expect(resolveWikiTarget(list, "x/y/Note")!.note.path).toBe("x/y/note.md");
  });

  it("matches stem or title, case-insensitively, shortest path wins", () => {
    const r = resolveWikiTarget(list, "meeting tsn")!;
    expect(r.note.path).toBe("Meeting TSN.md");
    expect(r.ambiguous).toBe(true);
    expect(resolveWikiTarget(list, "TSN Sync")!.note.path).toBe("deep/dir/Meeting TSN.md");
    expect(resolveWikiTarget(list, "ÄRGER")!.note.path).toBe("ärger.md");
    expect(resolveWikiTarget(list, "ärger.md")!.note.path).toBe("ärger.md");
  });

  it("matches path suffixes and rejects unknown targets", () => {
    expect(resolveWikiTarget(list, "y/note")!.note.path).toBe("x/y/note.md");
    expect(resolveWikiTarget(list, "q/note")).toBeNull();
    expect(resolveWikiTarget(list, "nothing")).toBeNull();
    expect(resolveWikiTarget(list, "  ")).toBeNull();
    expect(linkKey(" A.MD ")).toBe("a");
  });
});
