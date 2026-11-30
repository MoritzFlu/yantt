import { describe, expect, it } from "vitest";
import { buildSections, colourVar, dateLabel, filterItems, itemKey, longDate, parseDuplicate, parseQuickAdd } from "../src/todo/model";
import { FakeTodo, SETTINGS, TODAY, group, item } from "./support/todo-fake";

const GROUPS = [group("paper", "Paper"), group("inbox", "Inbox"), group("home", "Home & Garden")];

describe("quick-add syntax", () => {
  const p = (s: string) => parseQuickAdd(s, GROUPS, SETTINGS.statuses);
  const bare = { group: null, status: null, scheduled: null, due: null, problems: [], hints: [] };
  it("plain text is just text (the inbox is the caller's default)", () => {
    expect(p("Ask Max about the testbed")).toEqual({ ...bare, text: "Ask Max about the testbed" });
  });
  it("reads @group, status:x, !scheduled and ^due anywhere in the line", () => {
    const r = p("@paper Ask Max !fri status:waiting about access ^12-03");
    expect(r.text).toBe("Ask Max about access");
    expect(r.group?.id).toBe("paper");
    expect(r).toMatchObject({ status: "waiting", scheduled: "fri", due: "12-03", problems: [], hints: [] });
  });
  it("matches a group by id, name or a unique prefix", () => {
    expect(p("water @home-&-garden").group?.id).toBe("home");
    expect(p("buy @Inbox").group?.id).toBe("inbox");
    expect(p("buy @ho").group?.id).toBe("home");
    expect(p("x status:in").status).toBe("in-progress");
  });
  it("never keeps an unknown or ambiguous @group / status word as text: it is a problem", () => {
    const r = p("mail @bob about status:later");
    expect(r.text).toBe("mail about");
    expect(r.problems.map((x) => [x.kind, x.token])).toEqual([["group", "@bob"], ["status", "status:later"]]);
    expect(r.problems[0]!.create).toBe("bob");
    const amb = parseQuickAdd("x @p", [group("paper", "Paper"), group("plan", "Plan")], SETTINGS.statuses);
    expect(amb.problems[0]!.message).toMatch(/did you mean Paper or Plan/);
    expect(amb.problems[0]!.create).toBeUndefined();
  });
  it("#status is the deprecated spelling with a hint; other hashtags are problems; #123 and escapes stay text", () => {
    const r = p("a #waiting");
    expect(r.status).toBe("waiting");
    expect(r.hints[0]).toMatch(/status:waiting/);
    expect(p("a #hashtag").problems[0]!.kind).toBe("status");
    expect(p("fix #123 \\@bob \\!wow").text).toBe("fix #123 @bob !wow");
  });
  it("! and ^ words are always dates (the core flags the unreadable ones)", () => {
    const r = p("a !someday !tom ^+2w");
    expect(r).toMatchObject({ text: "a", scheduled: "tom", due: "+2w" });
    expect(p("x^2").text).toBe("x^2");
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
