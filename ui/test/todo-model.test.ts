import { describe, expect, it } from "vitest";
import { buildSections, colourVar, dateLabel, filterItems, itemKey, longDate, parseDuplicate, parseQuickAdd } from "../src/todo/model";
import { FakeTodo, SETTINGS, TODAY, group, item } from "./support/todo-fake";

const GROUPS = [group("paper", "Paper"), group("inbox", "Inbox"), group("home", "Home & Garden")];

describe("quick-add syntax", () => {
  const p = (s: string) => parseQuickAdd(s, GROUPS, SETTINGS.statuses);
  it("plain text is just text (the inbox is the caller's default)", () => {
    expect(p("Ask Max about the testbed")).toEqual({ text: "Ask Max about the testbed", group: null, status: null, scheduled: null, due: null });
  });
  it("reads @group, #status, !scheduled and ^due anywhere in the line", () => {
    const r = p("@paper Ask Max !fri #waiting about access ^12-03");
    expect(r.text).toBe("Ask Max about access");
    expect(r.group?.id).toBe("paper");
    expect(r).toMatchObject({ status: "waiting", scheduled: "fri", due: "12-03" });
  });
  it("matches a group by name too and keeps unknown @ and # words as text", () => {
    expect(p("water @home-&-garden").group?.id).toBe("home");
    expect(p("buy @Inbox").group?.id).toBe("inbox");
    expect(p("mail @bob about #hashtag").text).toBe("mail @bob about #hashtag");
  });
  it("! and ^ words that are not dates stay text, like unknown @ and #", () => {
    expect(p("fix !important bug").text).toBe("fix !important bug");
    expect(p("x^2 and ^caret !wow").text).toBe("x^2 and ^caret !wow");
    const r = p("a !important !tom ^+2w ^later");
    expect(r).toMatchObject({ text: "a !important ^later", scheduled: "tom", due: "+2w" });
    for (const d of ["today", "Friday", "+3d", "2026-12-03", "12-3", "3.12."]) expect(p(`x !${d}`).scheduled).toBe(d);
    expect(p("x !13-40").scheduled).toBeNull();
  });
  it("a lone prefix is text", () => {
    expect(p("wow ! ^ @ #").text).toBe("wow ! ^ @ #");
  });
});

describe("dates", () => {
  it("labels relative to today", () => {
    expect(dateLabel("2026-11-29", TODAY)).toBe("today");
    expect(dateLabel("2026-11-30", TODAY)).toBe("tomorrow");
    expect(dateLabel("2026-11-28", TODAY)).toBe("yesterday");
    expect(dateLabel("2026-12-02", TODAY)).toBe("Wed");
    expect(dateLabel("2026-12-24", TODAY)).toBe("24 Dec");
    expect(dateLabel("2027-01-05", TODAY)).toBe("5 Jan 2027");
    expect(dateLabel("junk", TODAY)).toBe("junk");
  });
  it("long form", () => {
    expect(longDate("2026-11-30")).toBe("Mon 30 Nov 2026");
  });
});

describe("filters and sections", () => {
  const items = [
    item({ text: "a", group: "inbox", today: true }),
    item({ text: "b", group: "paper" }),
    item({ text: "c", group: "paper", status: "done", category: "done", today: true }),
    item({ text: "n", group: "notes/x.md", path: "notes/x.md", noteTask: true, line: 7 }),
  ];
  it("Today needs the flag and an open task; Open hides done; All shows everything", () => {
    expect(filterItems(items, "today").map((i) => i.text)).toEqual(["a"]);
    expect(filterItems(items, "open").map((i) => i.text)).toEqual(["a", "b", "n"]);
    expect(filterItems(items, "all")).toHaveLength(4);
  });
  it("sections: default group first, groups with tasks only, notes last", () => {
    const s = buildSections(items, GROUPS, SETTINGS, "all", null);
    expect(s.map((x) => x.id)).toEqual(["inbox", "paper", "note:notes/x.md"]);
    expect(s[2]).toMatchObject({ title: "notes/x", note: true });
  });
  it("a group filter hides the note sections", () => {
    expect(buildSections(items, GROUPS, SETTINGS, "all", "paper").map((x) => x.id)).toEqual(["paper"]);
  });
  it("keys use the block id once there is one", () => {
    expect(itemKey(item({ text: "x", id: "t-abc234" }))).toBe("t-abc234");
    expect(itemKey(item({ text: "x", line: 5 }))).toBe("todos/inbox.md:5");
  });
});

describe("small helpers", () => {
  it("colour names map to the task roles; anything else is gray", () => {
    expect(colourVar("blue")).toBe("var(--y-task-blue)");
    expect(colourVar("#ff0000")).toBe("var(--y-task-gray)");
    expect(colourVar(null)).toBe("var(--y-task-gray)");
  });
  it("reads the duplicate message of the core", () => {
    expect(parseDuplicate("duplicate in paper: the task (t-abc234) is in both groups, remove the old copy")).toEqual({ group: "paper", id: "t-abc234" });
    expect(parseDuplicate("something else")).toBeNull();
  });
  it("the fake backend loads", async () => {
    expect((await new FakeTodo([item({ text: "x" })]).load(false)).items).toHaveLength(1);
  });
});
