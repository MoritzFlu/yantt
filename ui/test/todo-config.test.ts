// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";

const dispatchMock = vi.hoisted(() => vi.fn());
vi.mock("../src/ipc", () => ({ dispatch: dispatchMock, onCoreEvent: () => () => {} }));

import { setNoteOpenImpl } from "../src/editor/navigate";
import { editStatuses, NOTES_TOML } from "../src/commands/todo";

describe("Tasks: Edit Statuses with the real deps", () => {
  beforeEach(() => dispatchMock.mockReset());

  it("opens an existing .notes.toml in an editor tab", async () => {
    dispatchMock.mockImplementation(async (c?: { type: string }) => (c?.type === "open" ? { type: "opened", data: { id: 7 } } : { type: "ok" }));
    const opened: string[] = [];
    const restore = setNoteOpenImpl((p) => void opened.push(p));
    await editStatuses();
    restore();
    expect(opened).toEqual([NOTES_TOML]);
    expect(dispatchMock.mock.calls.map((c) => c[0]?.type)).toEqual(["open", "close"]);
  });

  it("a missing file is created by the core (createNotesConfig, no note API) and then opened", async () => {
    dispatchMock.mockImplementation(async (c?: { type: string }) => {
      if (c?.type === "open") throw new Error("not found");
      return { type: "todoWritten", data: {} };
    });
    const opened: string[] = [];
    const restore = setNoteOpenImpl((p) => void opened.push(p));
    await editStatuses();
    restore();
    expect(dispatchMock.mock.calls.map((c) => c[0]?.type)).toEqual(["open", "createNotesConfig"]);
    expect(opened).toEqual([NOTES_TOML]);
  });
});
