// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { askLaunch, resolveClaude, type ClaudeInfo, type LaunchDeps } from "../src/terminal/claude-launch";
import { sendToClaude, type SendHost } from "../src/commands/claude";

function deps(info: ClaudeInfo, answers: boolean[] = [true]) {
  const log: string[] = [];
  const d: LaunchDeps = {
    info: async () => info,
    ask: async (p, f) => (log.push(`ask ${p} in ${f}`), answers.shift() ?? false),
    confirm: async (p) => void log.push(`confirm ${p}`),
    notify: (m) => void log.push(`notify ${m}`),
  };
  return { d, log };
}

afterEach(() => {
  document.body.innerHTML = "";
});

describe("D103 first launch of claude", () => {
  it("asks with the resolved path and folder, then remembers the confirmation", async () => {
    const { d, log } = deps({ path: "/usr/bin/claude", folder: "/home/me/notes", confirmed: false });
    expect(await resolveClaude(d)).toBe("/usr/bin/claude");
    expect(log).toEqual(["ask /usr/bin/claude in /home/me/notes", "confirm /usr/bin/claude"]);
  });

  it("does not ask again for a confirmed path, but asks for a changed one (the core reports confirmed per path)", async () => {
    const a = deps({ path: "/usr/bin/claude", folder: "/n", confirmed: true });
    expect(await resolveClaude(a.d)).toBe("/usr/bin/claude");
    expect(a.log).toEqual([]);
    const b = deps({ path: "/opt/claude/bin/claude", folder: "/n", confirmed: false });
    expect(await resolveClaude(b.d)).toBe("/opt/claude/bin/claude");
    expect(b.log[0]).toMatch(/^ask \/opt\/claude/);
  });

  it("declining starts nothing and confirms nothing", async () => {
    const { d, log } = deps({ path: "/usr/bin/claude", folder: "/n", confirmed: false }, [false]);
    expect(await resolveClaude(d)).toBeNull();
    expect(log.some((l) => l.startsWith("confirm"))).toBe(false);
  });

  it("not installed: says so and starts nothing", async () => {
    const { d, log } = deps({ path: null, folder: "/n", confirmed: false });
    expect(await resolveClaude(d)).toBeNull();
    expect(log).toHaveLength(1);
    expect(log[0]).toMatch(/notify claude was not found/);
  });

  it("the dialog shows the absolute path and the folder, and answers on its buttons", async () => {
    const p = askLaunch("/tmp/gui/bin/claude", "/tmp/gui/notes");
    const dlg = document.querySelector(".y-modal")!;
    expect(dlg.querySelector(".y-claude-path")!.textContent).toBe("/tmp/gui/bin/claude");
    expect(dlg.querySelector(".y-claude-folder")!.textContent).toBe("/tmp/gui/notes");
    [...dlg.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === "Start claude")!.click();
    expect(await p).toBe(true);
    expect(document.querySelector(".y-modal")).toBeNull();
    const q = askLaunch("/x/claude", "/n");
    [...document.querySelectorAll<HTMLButtonElement>(".y-modal button")].find((b) => b.textContent === "Cancel")!.click();
    expect(await q).toBe(false);
  });
});

describe("Sent confirmation", () => {
  it("tells how many lines went to claude and that Enter is still needed", async () => {
    const notes: string[] = [];
    const tab = {
      key: 1, title: "claude", readOnly: false, ended: false, lastFocus: 1,
      foreground: async () => "claude", bracketedPaste: () => true, pasteToClaude: async () => undefined, activate: () => undefined,
    };
    const host: SendHost = {
      tabs: () => [tab], spawnClaude: async () => null, reveal: () => undefined,
      notify: (m) => void notes.push(m), sleep: async () => undefined, now: () => 0,
    };
    expect(await sendToClaude("@n.md#L1-21\n```\nx\n```\n", host, 21)).toBe("sent");
    expect(notes).toEqual(["Sent 21 lines to claude. Press Enter in the terminal to submit."]);
    notes.length = 0;
    await sendToClaude("x", host, 1);
    expect(notes[0]).toMatch(/^Sent 1 line to claude/);
  });
});
