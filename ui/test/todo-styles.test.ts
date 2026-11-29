import { describe, expect, it } from "vitest";
// @ts-expect-error node builtins have no type declarations in this project
import { readFileSync } from "node:fs";
// @ts-expect-error node builtins have no type declarations in this project
import { resolve } from "node:path";

declare const process: { cwd(): string };
const css = (f: string): string => (readFileSync as (p: string, e: string) => string)((resolve as (...p: string[]) => string)(process.cwd(), "src/styles", f), "utf8");
const rule = (text: string, selector: string): string => {
  const m = new RegExp(`(?:^|\\})\\s*${selector.replace(/[.[\]]/g, "\\$&")}\\s*\\{([^}]*)\\}`, "m").exec(text);
  return m?.[1] ?? "";
};

describe("task chips never wrap", () => {
  it("status chips and field chips are white-space: nowrap", () => {
    expect(rule(css("tasks.css"), ".y-chip")).toMatch(/white-space:\s*nowrap/);
    expect(rule(css("preview.css"), ".y-field")).toMatch(/white-space:\s*nowrap/);
  });
});

describe("the Tasks header looks the same in Paper and Ink", () => {
  const tasks = css("tasks.css");
  it("uses theme roles only: no colour literals, no theme-specific selectors", () => {
    expect(tasks).not.toMatch(/#[0-9a-fA-F]{3,8}\b/);
    expect(tasks).not.toMatch(/rgba?\(|hsla?\(/);
    expect(tasks).not.toMatch(/data-theme|\.paper|\.ink|prefers-color-scheme/);
  });
  it("the group selector is the same component as the other header buttons and only narrows and clips it", () => {
    const own = rule(tasks, ".y-tasks-group");
    expect(own).not.toMatch(/background|border|font/);
    expect(own).toMatch(/max-width/);
    expect(rule(tasks, ".y-tasks-btn")).toMatch(/border:\s*1px solid var\(--y-ui-border\)/);
  });
});
